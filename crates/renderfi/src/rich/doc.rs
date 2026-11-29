//! The model of editable content: a list of blocks (paragraphs, headings,
//! quotes, list items), each with styled text ([`RichText`]).
//!
//! Every edit is a splice: blocks `at..at + n` become new blocks. The view
//! (view.rs) makes the nodes of only those blocks again, and the undo
//! history keeps the blocks before and after. Positions are (block, byte
//! offset in its text).
//!
//! The markup of the content (`to_markup`, `from_markup`) is a small part
//! of HTML: p, h1 to h6, blockquote, ul, ol, li, strong, em, u, s, code,
//! a, br, and spans with a `style` of color, background-color,
//! font-size and font-family. `from_markup` also reads the HTML of other apps (the
//! clipboard): it keeps what it knows and drops the rest.

use rf_text::{Attrs, RichText, grapheme};
use std::sync::Arc;

/// What a block is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum BlockKind {
    #[default]
    Paragraph,
    /// h1 to h6.
    Heading(u8),
    Quote,
    /// An item of a bullet list (ul).
    Bullet,
    /// An item of a numbered list (ol).
    Numbered,
}

impl BlockKind {
    pub fn is_list(self) -> bool {
        matches!(self, BlockKind::Bullet | BlockKind::Numbered)
    }
}

/// `text-align` of a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    Justify,
}

impl Align {
    pub(crate) fn css(self) -> &'static str {
        match self {
            Align::Start => "start",
            Align::Center => "center",
            Align::End => "end",
            Align::Justify => "justify",
        }
    }
}

/// One block of editable content.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Block {
    pub kind: BlockKind,
    /// The depth of a list item (0: the first level), else steps of 40 px.
    pub indent: u8,
    pub align: Align,
    pub text: RichText,
}

impl Block {
    pub fn new(kind: BlockKind, text: RichText) -> Block {
        Block { kind, text, ..Block::default() }
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The same block with other text.
    pub fn with_text(&self, text: RichText) -> Block {
        Block { kind: self.kind, indent: self.indent, align: self.align, text }
    }

    /// What decides the nodes around the text (not the text itself).
    pub(crate) fn shape(&self) -> (BlockKind, u8, Align) {
        (self.kind, self.indent, self.align)
    }
}

/// A place in the content: a block and a byte offset in its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct Pos {
    pub block: usize,
    pub offset: usize,
}

impl Pos {
    pub fn new(block: usize, offset: usize) -> Pos {
        Pos { block, offset }
    }
}

/// A selection: where it started and where the caret is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Sel {
    pub anchor: Pos,
    pub focus: Pos,
}

impl Sel {
    pub fn caret(p: Pos) -> Sel {
        Sel { anchor: p, focus: p }
    }

    pub fn is_collapsed(&self) -> bool {
        self.anchor == self.focus
    }

    /// The two ends in text order.
    pub fn ordered(&self) -> (Pos, Pos) {
        if self.anchor <= self.focus { (self.anchor, self.focus) } else { (self.focus, self.anchor) }
    }
}

/// What an edit did: the blocks `at..at + removed.len()` became the
/// `inserted` blocks now at `at`.
#[derive(Clone, Debug, PartialEq)]
pub struct Splice {
    pub at: usize,
    pub removed: Vec<Block>,
    pub inserted: usize,
}

/// The content: never without a block.
#[derive(Clone, Debug, PartialEq)]
pub struct Doc {
    pub blocks: Vec<Block>,
}

impl Default for Doc {
    fn default() -> Doc {
        Doc { blocks: vec![Block::default()] }
    }
}

impl Doc {
    /// A document of plain paragraphs, one per line of `text`.
    pub fn plain(text: &str) -> Doc {
        Doc { blocks: text.split('\n').map(|l| Block::new(BlockKind::Paragraph, RichText::plain(l))).collect() }
    }

    /// Only one empty paragraph: what `:placeholder-shown` means here.
    pub fn is_empty(&self) -> bool {
        self.blocks.len() == 1 && self.blocks[0].is_empty() && self.blocks[0].kind == BlockKind::Paragraph
    }

    pub fn end(&self) -> Pos {
        let last = self.blocks.len() - 1;
        Pos::new(last, self.blocks[last].len())
    }

    /// `p` inside the content, on the start of a character.
    pub fn clamp(&self, p: Pos) -> Pos {
        let block = p.block.min(self.blocks.len() - 1);
        let text = &self.blocks[block].text.text;
        Pos::new(block, grapheme::floor_boundary(text, p.offset.min(text.len())))
    }

    /// The text of all blocks, one line each.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for (i, b) in self.blocks.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&b.text.text);
        }
        out
    }

    /// The blocks from `a` to `b`: the first and the last one in part.
    pub fn slice(&self, a: Pos, b: Pos) -> Vec<Block> {
        let (a, b) = (self.clamp(a.min(b)), self.clamp(a.max(b)));
        if a.block == b.block {
            let x = &self.blocks[a.block];
            return vec![x.with_text(x.text.slice(a.offset, b.offset))];
        }
        let mut out = Vec::with_capacity(b.block - a.block + 1);
        let first = &self.blocks[a.block];
        out.push(first.with_text(first.text.slice(a.offset, first.len())));
        out.extend(self.blocks[a.block + 1..b.block].iter().cloned());
        let last = &self.blocks[b.block];
        out.push(last.with_text(last.text.slice(0, b.offset)));
        out
    }

    /// The plain text from `a` to `b` (blocks joined by line breaks).
    pub fn slice_text(&self, a: Pos, b: Pos) -> String {
        let blocks = self.slice(a, b);
        blocks.iter().map(|b| b.text.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    /// Put `frag` in place of `a..b`. One block of `frag` goes into the
    /// block at `a` (which keeps its kind); more blocks split it: the
    /// first joins the text before `a`, the last the text after `b` (and
    /// gives its kind), the ones between come as they are. Returns what
    /// changed and the place after the inserted content.
    pub fn replace(&mut self, a: Pos, b: Pos, frag: &[Block]) -> (Splice, Pos) {
        let (a, b) = (self.clamp(a.min(b)), self.clamp(a.max(b)));
        let first = &self.blocks[a.block];
        let last = &self.blocks[b.block];
        let left = first.text.slice(0, a.offset);
        let right = last.text.slice(b.offset, last.len());
        let mut new = Vec::with_capacity(frag.len().max(1));
        let caret;
        if frag.len() <= 1 {
            let mut t = left;
            if let Some(f) = frag.first() {
                t.push_rich(&f.text);
            }
            caret = Pos::new(a.block, t.len());
            t.push_rich(&right);
            new.push(first.with_text(tidy(t)));
        } else {
            let n = frag.len();
            let mut t0 = left;
            t0.push_rich(&frag[0].text);
            new.push(first.with_text(tidy(t0)));
            new.extend(frag[1..n - 1].iter().cloned());
            let mut tl = frag[n - 1].text.clone();
            caret = Pos::new(a.block + n - 1, tl.len());
            tl.push_rich(&right);
            new.push(frag[n - 1].with_text(tidy(tl)));
        }
        let inserted = new.len();
        let removed: Vec<Block> = self.blocks.splice(a.block..=b.block, new).collect();
        (Splice { at: a.block, removed, inserted }, caret)
    }

    /// Replace the blocks `at..at + count` with `new` (undo, redo).
    pub fn splice(&mut self, at: usize, count: usize, new: Vec<Block>) -> Splice {
        let inserted = new.len();
        let removed: Vec<Block> = self.blocks.splice(at..at + count, new).collect();
        if self.blocks.is_empty() {
            self.blocks.push(Block::default());
        }
        Splice { at, removed, inserted }
    }

    /// Change the style of the text from `a` to `b` with `f`.
    pub fn restyle(&mut self, a: Pos, b: Pos, f: &dyn Fn(&mut Attrs)) -> Splice {
        let (a, b) = (self.clamp(a.min(b)), self.clamp(a.max(b)));
        let new: Vec<Block> = (a.block..=b.block)
            .map(|i| {
                let blk = &self.blocks[i];
                let from = if i == a.block { a.offset } else { 0 };
                let to = if i == b.block { b.offset } else { blk.len() };
                let mut t = blk.text.clone();
                if from < to {
                    t.restyle(from, to, f);
                }
                blk.with_text(t)
            })
            .collect();
        self.splice(a.block, b.block - a.block + 1, new)
    }

    /// Change the blocks `first..=last` with `f`.
    pub fn reshape(&mut self, first: usize, last: usize, f: &mut dyn FnMut(usize, &mut Block)) -> Splice {
        let new: Vec<Block> = (first..=last)
            .map(|i| {
                let mut b = self.blocks[i].clone();
                f(i, &mut b);
                b
            })
            .collect();
        self.splice(first, last - first + 1, new)
    }

    /// The styles all the text from `a` to `b` has (`a == b`: the style of
    /// the character before `a`). A link counts when all of it has the
    /// same target.
    pub fn marks(&self, a: Pos, b: Pos) -> Attrs {
        self.marks_mixed(a, b).0
    }

    /// [`Doc::marks`], and which value styles (color, background, font
    /// size, font family) differ over the range: those are None in the
    /// marks then.
    pub fn marks_mixed(&self, a: Pos, b: Pos) -> (Attrs, MixedStyles) {
        let (a, b) = (self.clamp(a.min(b)), self.clamp(a.max(b)));
        if a == b {
            return (self.blocks[a.block].text.attrs_at(a.offset), MixedStyles::default());
        }
        let mut all: Option<Attrs> = None;
        let mut mixed = MixedStyles::default();
        for i in a.block..=b.block {
            let t = &self.blocks[i].text;
            let from = if i == a.block { a.offset } else { 0 };
            let to = if i == b.block { b.offset } else { t.len() };
            if from >= to {
                continue;
            }
            let plain = Attrs::default();
            let spans: Vec<(std::ops::Range<usize>, &Attrs)> = if t.runs.is_empty() { vec![(0..t.len(), &plain)] } else { t.spans().collect() };
            for (r, at) in spans {
                if r.end <= from || r.start >= to {
                    continue;
                }
                all = Some(match all {
                    None => at.clone(),
                    Some(m) => {
                        mixed.color |= m.color != at.color;
                        mixed.background |= m.background != at.background;
                        mixed.font_size |= m.font_size != at.font_size;
                        mixed.font_family |= m.font_family != at.font_family;
                        Attrs {
                            bold: m.bold && at.bold,
                            italic: m.italic && at.italic,
                            underline: m.underline && at.underline,
                            strike: m.strike && at.strike,
                            code: m.code && at.code,
                            color: if mixed.color { None } else { m.color },
                            link: if m.link == at.link { m.link } else { None },
                            background: if mixed.background { None } else { m.background },
                            font_size: if mixed.font_size { None } else { m.font_size },
                            font_family: if mixed.font_family { None } else { m.font_family },
                        }
                    }
                });
            }
        }
        (all.unwrap_or_default(), mixed)
    }
}

/// Which value styles differ over a selection ([`Doc::marks_mixed`],
/// `TextFormat::mixed`): a toolbar shows them as mixed, not as unset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MixedStyles {
    pub color: bool,
    pub background: bool,
    pub font_size: bool,
    pub font_family: bool,
}

impl Doc {
    /// Keep the lists well formed after a splice: a list item is at most one
    /// level deeper than the item before it (the first item of a list is at
    /// the first level). Blocks after the splice that this changes join it.
    pub(crate) fn normalize_lists(&mut self, sp: &mut Splice) {
        let mut i = sp.at;
        let mut end = sp.at + sp.inserted;
        while i < self.blocks.len() {
            let max = match i.checked_sub(1).map(|p| &self.blocks[p]) {
                Some(p) if p.kind.is_list() && self.blocks[i].kind.is_list() => p.indent + 1,
                _ => 0,
            };
            let b = &self.blocks[i];
            let bad = b.kind.is_list() && b.indent > max;
            if !bad && i >= end {
                break;
            }
            if bad {
                if i >= end {
                    sp.removed.push(b.clone());
                    sp.inserted += 1;
                    end = i + 1;
                }
                self.blocks[i].indent = max;
            }
            i += 1;
        }
    }
}

/// `t` without runs when they are all plain.
fn tidy(mut t: RichText) -> RichText {
    if t.runs.iter().all(|(_, a)| a.is_plain()) {
        t.runs.clear();
    }
    t
}

// ---- markup out ---------------------------------------------------------

/// Text for markup: `&`, `<`, `>` and `"` as entities, and the spaces that
/// white space collapsing would take away (at the ends, one after another)
/// as `&#32;`, so a round trip keeps them.
pub(crate) fn escape_text(s: &str, out: &mut String) {
    let mut prev: Option<char> = None;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            ' ' if prev.is_none() || prev == Some(' ') || it.peek().is_none() => out.push_str("&#32;"),
            '\t' => out.push_str("&#9;"),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
        prev = Some(c);
    }
}

/// Like [`escape_text`] for a piece of a block's text: `prev` and `next`
/// are the characters around it in the block (None at its ends). A space
/// is written as `&#32;` only where it would collapse: at the start or end
/// of the block or of a line, or after another space.
fn escape_piece(s: &str, prev: Option<char>, next: Option<char>, out: &mut String) {
    let mut prev = prev;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        let after = it.peek().copied().or(next);
        match c {
            ' ' if matches!(prev, None | Some(' ' | '\n')) || matches!(after, None | Some('\n')) => out.push_str("&#32;"),
            '\t' => out.push_str("&#9;"),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
        prev = Some(c);
    }
}

/// `s` with `&`, `<`, `>` and `"` written as entities.
fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

/// The inline content of a block as markup.
pub(crate) fn inline_markup(t: &RichText, out: &mut String) {
    let plain = Attrs::default();
    let spans: Vec<(std::ops::Range<usize>, &Attrs)> = if t.runs.is_empty() { vec![(0..t.len(), &plain)] } else { t.spans().collect() };
    for (r, a) in spans {
        let mut close = Vec::new();
        if let Some(href) = &a.link {
            out.push_str("<a href=\"");
            escape(href, out);
            out.push_str("\">");
            close.push("</a>");
        }
        let style = span_style(a);
        if !style.is_empty() {
            out.push_str("<span style=\"");
            escape(&style, out);
            out.push_str("\">");
            close.push("</span>");
        }
        for (on, tag) in [(a.bold, "strong"), (a.italic, "em"), (a.underline, "u"), (a.strike, "s"), (a.code, "code")] {
            if on {
                out.push('<');
                out.push_str(tag);
                out.push('>');
                close.push(match tag {
                    "strong" => "</strong>",
                    "em" => "</em>",
                    "u" => "</u>",
                    "s" => "</s>",
                    _ => "</code>",
                });
            }
        }
        let mut at = r.start;
        for (i, line) in t.text[r].split('\n').enumerate() {
            if i > 0 {
                out.push_str("<br>");
                at += 1;
            }
            let prev = t.text[..at].chars().next_back();
            let next = t.text[at + line.len()..].chars().next();
            escape_piece(line, prev, next, out);
            at += line.len();
        }
        for c in close.iter().rev() {
            out.push_str(c);
        }
    }
}

/// A color as CSS: `#rrggbb`, or `#rrggbbaa` when it is not opaque.
pub(crate) fn css_color(c: u32) -> String {
    let (a, r, g, b) = (c >> 24, (c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff);
    if a == 0xff { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") }
}

/// A font size of [`Attrs::font_size`] (hundredths of a pixel) as CSS.
pub(crate) fn css_size(hundredths: u32) -> String {
    if hundredths.is_multiple_of(100) { format!("{}px", hundredths / 100) } else { format!("{}px", hundredths as f32 / 100.0) }
}

/// The CSS of the value styles of a run (color, background, font size and
/// family), such as `color: #e5534b; font-size: 18px`. Empty when it has
/// none.
pub(crate) fn span_style(a: &Attrs) -> String {
    let mut parts = Vec::new();
    if let Some(c) = a.color {
        parts.push(format!("color: {}", css_color(c)));
    }
    if let Some(c) = a.background {
        parts.push(format!("background-color: {}", css_color(c)));
    }
    if let Some(s) = a.font_size {
        parts.push(format!("font-size: {}", css_size(s)));
    }
    if let Some(f) = &a.font_family {
        parts.push(format!("font-family: {f}"));
    }
    parts.join("; ")
}

/// A CSS font size in hundredths of a pixel: `px`, `pt`, `rem` (16 px),
/// a number, or a keyword (`small` ... `xx-large`). Sizes relative to the
/// parent (`em`, `%`, `smaller`) give None.
pub(crate) fn parse_font_size(v: &str) -> Option<u32> {
    let v = v.trim().to_ascii_lowercase();
    let px = match v.as_str() {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => 16.0,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "xxx-large" => 48.0,
        _ => {
            let (num, unit) = v.split_at(v.find(|c: char| c.is_ascii_alphabetic() || c == '%').unwrap_or(v.len()));
            let n: f32 = num.trim().parse().ok()?;
            match unit {
                "" | "px" => n,
                "pt" => n * 4.0 / 3.0,
                "rem" => n * 16.0,
                _ => return None,
            }
        }
    };
    (px > 0.0 && px <= 2000.0).then(|| (px * 100.0).round() as u32)
}

/// A CSS `font-family` list, cleaned: None when empty or `inherit`.
pub(crate) fn parse_font_family(v: &str) -> Option<Arc<str>> {
    let v = v.trim();
    (!v.is_empty() && !matches!(v.to_ascii_lowercase().as_str(), "inherit" | "initial" | "unset")).then(|| Arc::from(v))
}

/// The `style` attribute of a block (empty for the defaults).
fn block_style(b: &Block, indent: bool) -> String {
    let mut parts = Vec::new();
    if b.align != Align::Start {
        parts.push(format!("text-align: {}", b.align.css()));
    }
    if indent && b.indent > 0 {
        parts.push(format!("padding-inline-start: {}px", 40 * b.indent as u32));
    }
    if parts.is_empty() { String::new() } else { format!(" style=\"{}\"", parts.join("; ")) }
}

/// The blocks as markup (see the module documentation).
pub fn to_markup(blocks: &[Block]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < blocks.len() {
        let b = &blocks[i];
        if b.kind.is_list() {
            let end = list_run_end(blocks, i);
            list_markup(&blocks[i..end], &mut out);
            i = end;
            continue;
        }
        let tag = match b.kind {
            BlockKind::Heading(n) => format!("h{}", n.clamp(1, 6)),
            BlockKind::Quote => "blockquote".to_string(),
            _ => "p".to_string(),
        };
        out.push('<');
        out.push_str(&tag);
        out.push_str(&block_style(b, true));
        out.push('>');
        inline_markup(&b.text, &mut out);
        out.push_str("</");
        out.push_str(&tag);
        out.push('>');
        i += 1;
    }
    out
}

/// The end of the run of list items that starts at `i`: one list at the
/// first level (an item of the other kind at the first level starts the
/// next list).
pub(crate) fn list_run_end(blocks: &[Block], i: usize) -> usize {
    let kind = blocks[i].kind;
    let mut j = i + 1;
    while j < blocks.len() && blocks[j].kind.is_list() && !(blocks[j].indent == 0 && blocks[j].kind != kind) {
        j += 1;
    }
    j
}

/// A run of list items as nested ul and ol elements.
fn list_markup(items: &[Block], out: &mut String) {
    let tag = |k: BlockKind| if k == BlockKind::Numbered { "ol" } else { "ul" };
    // the open lists: their kind; an li is open after each item
    let mut open: Vec<BlockKind> = Vec::new();
    for b in items {
        let depth = (b.indent as usize).min(open.len());
        while open.len() > depth + 1 {
            let k = open.pop().unwrap();
            out.push_str("</li></");
            out.push_str(tag(k));
            out.push('>');
        }
        if open.len() == depth + 1 && open[depth] != b.kind && depth > 0 {
            let k = open.pop().unwrap();
            out.push_str("</li></");
            out.push_str(tag(k));
            out.push('>');
        }
        if open.len() < depth + 1 {
            out.push('<');
            out.push_str(tag(b.kind));
            out.push('>');
            open.push(b.kind);
        } else {
            out.push_str("</li>");
        }
        out.push_str("<li");
        out.push_str(&block_style(b, false));
        out.push('>');
        inline_markup(&b.text, out);
    }
    while let Some(k) = open.pop() {
        out.push_str("</li></");
        out.push_str(tag(k));
        out.push('>');
    }
}

// ---- markup in ----------------------------------------------------------

/// The value of attribute `name` in the inside of a tag (`a href="x"`).
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(k) = lower[from..].find(name) {
        let at = from + k;
        from = at + name.len();
        let before = lower[..at].chars().last();
        if !before.is_some_and(|c| c.is_whitespace()) {
            continue;
        }
        let rest = tag[at + name.len()..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else { continue };
        let rest = rest.trim_start();
        let value = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => rest[1..].split(q).next().unwrap_or(""),
            _ => rest.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or(""),
        };
        return Some(unescape(value));
    }
    None
}

/// `s` with its entities decoded.
pub(crate) fn unescape(s: &str) -> String {
    unescape_with(s, false)
}

/// A space written as `&#32;`, while the text is read: it is kept where
/// white space collapses (see [`escape_text`]).
const KEPT_SPACE: char = '\u{E000}';

/// [`unescape`]; with `mark`, `&#32;` gives [`KEPT_SPACE`].
fn unescape_with(s: &str, mark: bool) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(k) = rest.find('&') {
        out.push_str(&rest[..k]);
        rest = &rest[k + 1..];
        let end = rest.find(';').filter(|&e| e <= 10);
        let decoded = end.and_then(|e| {
            let name = &rest[..e];
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                "#32" if mark => KEPT_SPACE,
                _ => {
                    let n = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")).map(|h| u32::from_str_radix(h, 16)).or_else(|| name.strip_prefix('#').map(|d| d.parse::<u32>()))?.ok()?;
                    char::from_u32(n)?
                }
            };
            Some((c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out
}

/// What a block element in the markup says.
#[derive(Clone, Copy)]
struct Ctx {
    kind: BlockKind,
    indent: u8,
    align: Align,
    /// How many blocks there were when the element opened.
    start: usize,
}

fn parse_style(style: &str, attrs: &mut Attrs, align: Option<&mut Align>, indent: Option<&mut u8>) {
    let mut align = align;
    let mut indent = indent;
    for decl in style.split(';') {
        let Some((k, raw)) = decl.split_once(':') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), raw.trim().to_ascii_lowercase());
        match k.as_str() {
            "color" => attrs.color = rf_core::value::parse_color(&v).or(attrs.color),
            // (a background that is an image or a gradient is not a highlight)
            "background-color" | "background" => {
                if let Some(c) = rf_core::value::parse_color(&v) {
                    attrs.background = (c >> 24 != 0).then_some(c);
                }
            }
            "font-size" => attrs.font_size = parse_font_size(&v).or(attrs.font_size),
            "font-family" => {
                if let Some(f) = parse_font_family(raw) {
                    attrs.font_family = Some(f);
                }
            }
            "font-weight" if v == "bold" || v == "bolder" || v.parse::<u32>().is_ok_and(|w| w >= 600) => attrs.bold = true,
            "font-style" if v == "italic" || v == "oblique" => attrs.italic = true,
            "text-decoration" | "text-decoration-line" => {
                attrs.underline |= v.contains("underline");
                attrs.strike |= v.contains("line-through");
            }
            "text-align" => {
                if let Some(a) = align.as_deref_mut() {
                    *a = match v.as_str() {
                        "center" => Align::Center,
                        "right" | "end" => Align::End,
                        "justify" => Align::Justify,
                        _ => Align::Start,
                    };
                }
            }
            "padding-inline-start" | "padding-left" | "margin-left" => {
                if let Some(i) = indent.as_deref_mut() {
                    let px: f32 = v.trim_end_matches("px").trim().parse().unwrap_or(0.0);
                    *i = (px / 40.0).round().clamp(0.0, 8.0) as u8;
                }
            }
            _ => {}
        }
    }
}

/// Read markup (or the HTML of another app) into blocks. Never fails:
/// what it does not know it reads as text or drops. `plain`: keep only
/// the text and the paragraphs (contenteditable="plaintext-only").
pub fn from_markup(src: &str, plain: bool) -> Vec<Block> {
    let mut p = Parser { blocks: Vec::new(), cur: None, marks: Vec::new(), ctx: vec![Ctx { kind: BlockKind::Paragraph, indent: 0, align: Align::Start, start: 0 }], lists: Vec::new(), pre: 0, skip: 0, space: false, plain };
    let mut rest = src;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |k| &r[k + 3..]);
            continue;
        }
        if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!' || c == '?') {
            let Some(end) = rest.find('>') else { break };
            let inner = &rest[1..end];
            rest = &rest[end + 1..];
            p.tag(inner);
            continue;
        }
        let end = rest.find('<').filter(|&k| k > 0).unwrap_or(rest.len());
        let end = if end == 0 { 1 } else { end };
        let (text, r) = rest.split_at(end);
        rest = r;
        if p.skip == 0 {
            p.text(text);
        }
    }
    p.flush();
    if p.blocks.is_empty() {
        p.blocks.push(Block::default());
    }
    let mut doc = Doc { blocks: p.blocks };
    let n = doc.blocks.len();
    doc.normalize_lists(&mut Splice { at: 0, removed: Vec::new(), inserted: n });
    doc.blocks
}

struct Parser {
    blocks: Vec<Block>,
    /// The block being read, when some content came for it.
    cur: Option<Block>,
    /// The open inline elements and what each one turns on.
    marks: Vec<(String, Attrs)>,
    /// The open block elements (the last one decides the next block).
    ctx: Vec<Ctx>,
    /// The open lists: numbered or not.
    lists: Vec<bool>,
    /// Inside `pre`: white space is kept.
    pre: u32,
    /// Inside `script`, `style`, `head`: nothing is read.
    skip: u32,
    /// A space waits to be written (white space collapses to one space).
    space: bool,
    plain: bool,
}

impl Parser {
    fn attrs(&self) -> Attrs {
        let mut a = Attrs::default();
        if self.plain {
            return a;
        }
        for (_, m) in &self.marks {
            a.bold |= m.bold;
            a.italic |= m.italic;
            a.underline |= m.underline;
            a.strike |= m.strike;
            a.code |= m.code;
            if m.link.is_some() {
                a.link = m.link.clone();
            }
            // (an inner element's value wins)
            a.color = m.color.or(a.color);
            a.background = m.background.or(a.background);
            a.font_size = m.font_size.or(a.font_size);
            if m.font_family.is_some() {
                a.font_family = m.font_family.clone();
            }
        }
        a
    }

    fn block(&mut self) -> &mut Block {
        if self.cur.is_none() {
            let c = *self.ctx.last().unwrap();
            let kind = if self.plain { BlockKind::Paragraph } else { c.kind };
            self.cur = Some(Block { kind, indent: if self.plain { 0 } else { c.indent }, align: if self.plain { Align::Start } else { c.align }, text: RichText::default() });
            self.space = false;
        }
        self.cur.as_mut().unwrap()
    }

    fn push(&mut self, s: &str) {
        let a = self.attrs();
        self.block().text.push(s, &a);
    }

    /// Text of the markup (with its entities).
    fn text(&mut self, raw: &str) {
        if self.pre > 0 {
            let s = unescape(raw);
            for (i, line) in s.split('\n').enumerate() {
                if i > 0 {
                    self.push("\n");
                }
                if !line.is_empty() {
                    self.push(line);
                }
            }
            return;
        }
        // white space collapses to one space, never at the start of a
        // block or of a line (a space at the end goes when the block ends)
        let mut run = String::new();
        let mut last_space = self.cur.as_ref().is_none_or(|b| b.text.text.is_empty() || b.text.text.ends_with([' ', '\n']));
        for c in raw.chars() {
            if c.is_ascii_whitespace() {
                if !last_space {
                    run.push(' ');
                    last_space = true;
                }
            } else {
                run.push(c);
                last_space = false;
            }
        }
        if !run.is_empty() {
            self.push(&unescape_with(&run, true));
        }
    }

    /// End the block being read.
    fn flush(&mut self) {
        if let Some(mut b) = self.cur.take() {
            // (a space at the end of a block does not show)
            if self.pre == 0 {
                let keep = b.text.text.trim_end_matches(' ').len();
                if keep < b.text.len() {
                    b.text = b.text.slice(0, keep);
                }
            }
            // the kept spaces are spaces
            if b.text.text.contains(KEPT_SPACE) {
                let mut t = RichText::default();
                let plain = Attrs::default();
                let spans: Vec<(std::ops::Range<usize>, Attrs)> = if b.text.runs.is_empty() { vec![(0..b.text.len(), plain)] } else { b.text.spans().map(|(r, a)| (r, a.clone())).collect() };
                for (r, a) in spans {
                    t.push(&b.text.text[r].replace(KEPT_SPACE, " "), &a);
                }
                b.text = t;
            }
            self.blocks.push(Block { text: tidy(b.text), ..b });
        }
        self.space = false;
    }

    fn open_block(&mut self, c: Ctx) {
        self.flush();
        self.ctx.push(Ctx { start: self.blocks.len(), ..c });
    }

    fn close_block(&mut self) {
        // an element that was opened but holds nothing is still a block (`<p></p>`)
        if self.cur.is_none() && self.ctx.len() > 1 && self.ctx.last().is_some_and(|c| c.start == self.blocks.len()) {
            self.block();
        }
        self.flush();
        if self.ctx.len() > 1 {
            self.ctx.pop();
        }
    }

    fn tag(&mut self, inner: &str) {
        let closing = inner.starts_with('/');
        let body = inner.trim_start_matches('/').trim_end_matches('/');
        let name: String = body.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect::<String>().to_ascii_lowercase();
        if name.is_empty() {
            return;
        }
        if matches!(name.as_str(), "script" | "style" | "head" | "title") {
            if closing {
                self.skip = self.skip.saturating_sub(1);
            } else if !inner.ends_with('/') {
                self.skip += 1;
            }
            return;
        }
        if self.skip > 0 {
            return;
        }
        let top = *self.ctx.last().unwrap();
        let mut style_attrs = Attrs::default();
        let mut align = top.align;
        let mut indent = 0u8;
        if !closing && let Some(style) = attr(body, "style") {
            parse_style(&style, &mut style_attrs, Some(&mut align), Some(&mut indent));
        }
        match name.as_str() {
            "br" if !closing => {
                // (a space before a line break does not show)
                if let Some(b) = self.cur.as_mut()
                    && b.text.text.ends_with(' ')
                    && self.pre == 0
                {
                    let keep = b.text.len() - 1;
                    b.text = b.text.slice(0, keep);
                }
                self.push("\n");
            }
            "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "nav" | "aside" | "figure" | "figcaption" | "dt" | "dd" | "tr" | "caption" | "text" | "box" | "address" => {
                if closing {
                    self.close_block();
                } else {
                    let kind = if top.kind == BlockKind::Quote || top.kind.is_list() { top.kind } else { BlockKind::Paragraph };
                    let ind = if top.kind.is_list() { top.indent } else { top.indent.saturating_add(indent) };
                    self.open_block(Ctx { kind, indent: ind, align, start: 0 });
                }
            }
            "pre" => {
                if closing {
                    self.pre = self.pre.saturating_sub(1);
                    self.close_block();
                } else {
                    self.pre += 1;
                    self.open_block(Ctx { kind: BlockKind::Paragraph, indent: top.indent, align, start: 0 });
                }
            }
            h if h.len() == 2 && h.starts_with('h') && h.as_bytes()[1].is_ascii_digit() => {
                let n = h.as_bytes()[1] - b'0';
                if !(1..=6).contains(&n) {
                    return;
                }
                if closing {
                    self.close_block();
                } else {
                    self.open_block(Ctx { kind: BlockKind::Heading(n), indent: top.indent + indent, align, start: 0 });
                }
            }
            "blockquote" => {
                if closing {
                    self.close_block();
                } else {
                    self.open_block(Ctx { kind: BlockKind::Quote, indent: top.indent + indent, align, start: 0 });
                }
            }
            "ul" | "ol" => {
                if closing {
                    self.flush();
                    self.lists.pop();
                } else {
                    // a list in an item that has no text yet: the item is a block of its own
                    if top.kind.is_list() && self.cur.is_none() && top.start == self.blocks.len() && self.ctx.len() > 1 {
                        self.block();
                    }
                    self.flush();
                    self.lists.push(name == "ol");
                }
            }
            "li" => {
                if closing {
                    self.close_block();
                } else {
                    let ordered = self.lists.last().copied().unwrap_or(false);
                    let depth = self.lists.len().saturating_sub(1).min(8) as u8;
                    self.open_block(Ctx { kind: if ordered { BlockKind::Numbered } else { BlockKind::Bullet }, indent: depth, align, start: 0 });
                }
            }
            _ => {
                // inline elements: what they turn on
                if closing {
                    if let Some(k) = self.marks.iter().rposition(|(n, _)| *n == name) {
                        self.marks.truncate(k);
                    }
                    return;
                }
                let mut a = style_attrs;
                match name.as_str() {
                    "strong" | "b" => a.bold = true,
                    "em" | "i" | "cite" | "dfn" | "var" => a.italic = true,
                    "u" | "ins" => a.underline = true,
                    "s" | "del" | "strike" => a.strike = true,
                    "code" | "kbd" | "samp" | "tt" => a.code = true,
                    "a" => a.link = attr(body, "href").or_else(|| attr(body, "data-href")).map(Arc::from),
                    // a highlight (TipTap's Highlight: the color in data-color or the style)
                    "mark" => {
                        let c = attr(body, "data-color").and_then(|c| rf_core::value::parse_color(&c));
                        a.background = a.background.or(c).or(Some(0xFFFF_FF00));
                    }
                    // the old font element of word processors
                    "font" => {
                        a.color = a.color.or_else(|| attr(body, "color").and_then(|c| rf_core::value::parse_color(&c)));
                        a.font_family = a.font_family.or_else(|| attr(body, "face").and_then(|f| parse_font_family(&f)));
                    }
                    "span" => {
                        // the classes the view gives spans without the HTML preset
                        if let Some(class) = attr(body, "class") {
                            for c in class.split_whitespace() {
                                match c {
                                    "u" => a.underline = true,
                                    "s" => a.strike = true,
                                    "a" => a.link = attr(body, "data-href").map(Arc::from),
                                    _ => {}
                                }
                            }
                        }
                    }
                    _ => {}
                }
                if !inner.ends_with('/') {
                    self.marks.push((name, a));
                }
            }
        }
    }
}
