//! Block structure: headings, paragraphs, code, quotes, lists, tables and
//! rules, from lines. Inline content stays raw text here; [`crate::inline`]
//! reads it when a block is shown, so blocks that did not change are not
//! read again.

use std::hash::{DefaultHasher, Hash, Hasher};

/// Column alignment of a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

/// A block of a document. Text with inline markup (`*em*`, links ...) is
/// kept as raw text; [`crate::inline::parse`] reads it.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading { level: u8, text: String },
    Paragraph(String),
    /// A fenced or indented code block. `lang` is the first word of the fence's info.
    Code { lang: String, text: String },
    Quote(Vec<Block>),
    List { ordered: bool, start: u64, tight: bool, items: Vec<Item> },
    /// A GFM table: the head row, then the body rows (cells are raw text).
    Table { align: Vec<Align>, head: Vec<String>, rows: Vec<Vec<String>> },
    Rule,
    /// A formula on its own lines, between `$$` and `$$`: TeX math.
    Math(String),
}

/// One item of a list. `task`: `[ ]` (false) or `[x]` (true) at its start.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub task: Option<bool>,
    pub blocks: Vec<Block>,
}

/// A top-level block with a hash of its source lines: the same hash
/// means the same block, so a view can keep what it made for it.
#[derive(Clone, Debug, PartialEq)]
pub struct TopBlock {
    pub hash: u64,
    /// The first and one past the last source line.
    pub lines: (usize, usize),
    pub block: Block,
}

/// Parse a document into top-level blocks.
pub fn parse(src: &str) -> Vec<TopBlock> {
    let lines: Vec<String> = src.lines().map(expand_tabs).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut out = Vec::new();
    Parser { lines: &refs, depth: 0 }.blocks(0, refs.len(), &mut |block, from, to| {
        let mut h = DefaultHasher::new();
        refs[from..to].hash(&mut h);
        out.push(TopBlock { hash: h.finish(), lines: (from, to), block });
    });
    out
}

/// Parse lines into blocks (for nested content).
pub fn parse_lines(lines: &[&str]) -> Vec<Block> {
    let mut out = Vec::new();
    Parser { lines, depth: 0 }.blocks(0, lines.len(), &mut |b, _, _| out.push(b));
    out
}

/// How deep block quotes and lists can be inside each other. The parser
/// and every user of the blocks call themselves once per level, so text
/// from outside must not choose the depth. Deeper quotes and lists are
/// read as plain paragraphs.
pub const MAX_NESTING: usize = 32;

/// Tabs in the indentation to spaces, to the next multiple of 4 (what the
/// block rules need). Tabs after the first other character stay.
fn expand_tabs(line: &str) -> String {
    let lead = line.len() - line.trim_start_matches([' ', '\t']).len();
    if !line[..lead].contains('\t') {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 8);
    for c in line[..lead].chars() {
        if c == '\t' {
            let n = 4 - out.len() % 4;
            out.extend(std::iter::repeat_n(' ', n));
        } else {
            out.push(c);
        }
    }
    out.push_str(&line[lead..]);
    out
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// A blank line holds only spaces and tabs (CommonMark). A Unicode space
/// like U+00A0 is text, so byte offsets after a blank test stay on
/// character boundaries.
fn is_blank(line: &str) -> bool {
    line.bytes().all(|b| b.is_ascii_whitespace())
}

/// `###` heading: (level, text).
fn atx(line: &str) -> Option<(u8, String)> {
    if indent(line) > 3 {
        return None;
    }
    let t = line.trim_start();
    let level = t.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &t[level..];
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    // a closing run of # (after a space) is not part of the text
    let mut text = rest.trim();
    let stripped = text.trim_end_matches('#');
    if stripped.is_empty() || stripped.ends_with(' ') {
        text = stripped.trim_end();
    }
    Some((level as u8, text.to_string()))
}

/// A thematic break: three or more `*`, `-` or `_`, spaces allowed.
fn is_rule(line: &str) -> bool {
    if indent(line) > 3 {
        return false;
    }
    let t: Vec<u8> = line.bytes().filter(|&b| b != b' ').collect();
    t.len() >= 3 && matches!(t[0], b'*' | b'-' | b'_') && t.iter().all(|&b| b == t[0])
}

/// An opening code fence: (indent, char, length, info).
fn fence(line: &str) -> Option<(usize, u8, usize, String)> {
    let ind = indent(line);
    if ind > 3 {
        return None;
    }
    let t = &line[ind..];
    let c = *t.as_bytes().first()?;
    if c != b'`' && c != b'~' {
        return None;
    }
    let len = t.bytes().take_while(|&b| b == c).count();
    if len < 3 {
        return None;
    }
    let info = t[len..].trim();
    if c == b'`' && info.contains('`') {
        return None;
    }
    Some((ind, c, len, info.to_string()))
}

/// A list marker: (ordered, number, marker char, content column).
fn list_marker(line: &str) -> Option<(bool, u64, u8, usize)> {
    let ind = indent(line);
    if ind > 3 {
        return None;
    }
    let t = &line[ind..];
    let b = t.as_bytes();
    let (ordered, number, mark, width) = match b.first()? {
        b'-' | b'+' | b'*' => (false, 0, b[0], 1),
        b'0'..=b'9' => {
            let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
            if digits > 9 || !matches!(b.get(digits), Some(b'.') | Some(b')')) {
                return None;
            }
            (true, t[..digits].parse().ok()?, b[digits], digits + 1)
        }
        _ => return None,
    };
    let rest = &t[width..];
    if rest.is_empty() || is_blank(rest) {
        return Some((ordered, number, mark, ind + width + 1));
    }
    if !rest.starts_with(' ') {
        return None;
    }
    // 1 to 4 spaces after the marker; 5 or more: the content is indented code
    let spaces = indent(rest);
    let pad = if spaces > 4 { 1 } else { spaces };
    Some((ordered, number, mark, ind + width + pad))
}

/// A table delimiter row: the alignment of each column.
fn delimiter_row(line: &str) -> Option<Vec<Align>> {
    let t = line.trim();
    if !t.contains('-') || indent(line) > 3 {
        return None;
    }
    let cells = split_row(t);
    let mut out = Vec::with_capacity(cells.len());
    for c in cells {
        let c = c.trim();
        let (l, r) = (c.starts_with(':'), c.ends_with(':'));
        let dashes = c.trim_matches(':');
        if dashes.is_empty() || !dashes.bytes().all(|b| b == b'-') {
            return None;
        }
        out.push(match (l, r) {
            (true, true) => Align::Center,
            (true, false) => Align::Left,
            (false, true) => Align::Right,
            _ => Align::None,
        });
    }
    Some(out)
}

/// The cells of a table row; `\|` is a pipe inside a cell.
pub fn split_row(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = if t.ends_with('|') && !t.ends_with("\\|") { &t[..t.len() - 1] } else { t };
    let mut cells = vec![String::new()];
    let mut chars = t.chars().peekable();
    let mut code = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                cells.last_mut().unwrap().push('|');
                chars.next();
            }
            '`' => {
                code = !code;
                cells.last_mut().unwrap().push(c);
            }
            '|' if !code => cells.push(String::new()),
            _ => cells.last_mut().unwrap().push(c),
        }
    }
    cells.into_iter().map(|c| c.trim().to_string()).collect()
}

struct Parser<'a> {
    lines: &'a [&'a str],
    /// How many quotes and list items are around these lines.
    depth: usize,
}

impl Parser<'_> {
    /// A formula block from line `from`: `$$` starts it and the next `$$`
    /// at the end of a line ends it. Lines inside are TeX, not Markdown
    /// (a line `- b` is not a list). Returns the TeX and the end line.
    fn math(&self, from: usize, to: usize) -> Option<(String, usize)> {
        let first = self.lines[from].trim_start().strip_prefix("$$").filter(|_| indent(self.lines[from]) <= 3)?;
        let mut tex = String::new();
        for j in from..to {
            let line = if j == from { first } else { self.lines[j] };
            if let Some(last) = line.trim_end().strip_suffix("$$").filter(|_| j > from || !line.trim().is_empty()) {
                tex.push_str(last);
                return Some((tex.trim().to_string(), j + 1));
            }
            if is_blank(line) && j > from {
                // a blank line ends a paragraph: this was not a formula
                return None;
            }
            tex.push_str(line);
            tex.push('\n');
        }
        None
    }

    /// Does this line start a block that ends a paragraph?
    fn interrupts(&self, line: &str) -> bool {
        atx(line).is_some()
            || is_rule(line)
            || fence(line).is_some()
            || line.trim_start().starts_with('>') && indent(line) <= 3
            || list_marker(line).is_some_and(|(ordered, n, _, col)| (!ordered || n == 1) && !is_blank(&line[col.min(line.len())..]))
    }

    /// Parse lines `from..to`; `emit(block, first line, end line)`.
    fn blocks(&self, from: usize, to: usize, emit: &mut dyn FnMut(Block, usize, usize)) {
        let lines = self.lines;
        let mut i = from;
        while i < to {
            let line = lines[i];
            if is_blank(line) {
                i += 1;
                continue;
            }
            let start = i;
            // indented code
            if indent(line) >= 4 {
                let mut end = i;
                let mut j = i;
                while j < to && (is_blank(lines[j]) || indent(lines[j]) >= 4) {
                    if !is_blank(lines[j]) {
                        end = j + 1;
                    }
                    j += 1;
                }
                let text: Vec<&str> = lines[i..end].iter().map(|l| if l.len() >= 4 { &l[4..] } else { "" }).collect();
                emit(Block::Code { lang: String::new(), text: text.join("\n") + "\n" }, start, end);
                i = end;
                continue;
            }
            if let Some((level, text)) = atx(line) {
                emit(Block::Heading { level, text }, start, i + 1);
                i += 1;
                continue;
            }
            if let Some((ind, c, len, info)) = fence(line) {
                let mut j = i + 1;
                let mut body = Vec::new();
                while j < to {
                    let l = lines[j];
                    let t = l.trim_start();
                    if indent(l) <= 3 && t.bytes().take_while(|&b| b == c).count() >= len && t.trim_end().bytes().all(|b| b == c) {
                        break;
                    }
                    // remove up to the fence's indent
                    body.push(&l[indent(l).min(ind)..]);
                    j += 1;
                }
                let mut text = body.join("\n");
                if !body.is_empty() {
                    text.push('\n');
                }
                let lang = info.split_whitespace().next().unwrap_or("").to_string();
                let end = (j + 1).min(to);
                emit(Block::Code { lang, text }, start, end);
                i = end;
                continue;
            }
            if let Some((tex, end)) = self.math(i, to) {
                emit(Block::Math(tex), start, end);
                i = end;
                continue;
            }
            if is_rule(line) {
                emit(Block::Rule, start, i + 1);
                i += 1;
                continue;
            }
            // (at the depth limit, quotes and lists are paragraph text)
            let nest = self.depth < MAX_NESTING;
            if nest && line.trim_start().starts_with('>') {
                let (inner, end) = self.quote_lines(i, to);
                let refs: Vec<&str> = inner.iter().map(String::as_str).collect();
                let mut blocks = Vec::new();
                Parser { lines: &refs, depth: self.depth + 1 }.blocks(0, refs.len(), &mut |b, _, _| blocks.push(b));
                emit(Block::Quote(blocks), start, end);
                i = end;
                continue;
            }
            if let Some(marker) = list_marker(line).filter(|_| nest) {
                let (block, end) = self.list(i, to, marker);
                emit(block, start, end);
                i = end;
                continue;
            }
            // a table: a row with pipes, then a delimiter row with as many cells
            if line.contains('|')
                && i + 1 < to
                && let Some(align) = delimiter_row(lines[i + 1])
                && split_row(line).len() == align.len()
            {
                let head = split_row(line);
                let mut rows = Vec::new();
                let mut j = i + 2;
                while j < to && !is_blank(lines[j]) && !self.interrupts(lines[j]) {
                    let mut row = split_row(lines[j]);
                    row.resize(align.len(), String::new());
                    rows.push(row);
                    j += 1;
                }
                emit(Block::Table { align, head, rows }, start, j);
                i = j;
                continue;
            }
            // a paragraph, maybe a setext heading
            let mut j = i + 1;
            let mut text = vec![line.trim_start()];
            let mut heading = None;
            while j < to {
                let l = lines[j];
                if is_blank(l) {
                    break;
                }
                if indent(l) <= 3 {
                    let t = l.trim();
                    if !t.is_empty() && t.bytes().all(|b| b == b'=') {
                        heading = Some(1);
                        j += 1;
                        break;
                    }
                    if !t.is_empty() && t.bytes().all(|b| b == b'-') {
                        heading = Some(2);
                        j += 1;
                        break;
                    }
                }
                if self.interrupts(l) {
                    break;
                }
                text.push(l.trim_start());
                j += 1;
            }
            let joined = text.join("\n").trim_end().to_string();
            emit(
                match heading {
                    Some(level) => Block::Heading { level, text: joined },
                    None => Block::Paragraph(joined),
                },
                start,
                j,
            );
            i = j;
        }
    }

    /// The lines of a block quote without their `>`, and where it ends.
    /// A paragraph line without `>` continues the quote (laziness).
    fn quote_lines(&self, from: usize, to: usize) -> (Vec<String>, usize) {
        let mut out: Vec<String> = Vec::new();
        let mut j = from;
        while j < to {
            let l = self.lines[j];
            let t = l.trim_start();
            if indent(l) <= 3 && t.starts_with('>') {
                let rest = &t[1..];
                out.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
            } else if !is_blank(l) && out.last().is_some_and(|p| !is_blank(p) && fence(p).is_none()) && !self.interrupts(l) {
                out.push(l.to_string());
            } else {
                break;
            }
            j += 1;
        }
        (out, j)
    }

    /// A list starting at line `from` with the first item's marker.
    fn list(&self, from: usize, to: usize, first: (bool, u64, u8, usize)) -> (Block, usize) {
        let (ordered, start, mark, _) = first;
        let lines = self.lines;
        let mut items: Vec<Vec<String>> = Vec::new();
        let mut gap_between = false;
        let mut j = from;
        while j < to {
            let Some((o, _, m, col)) = list_marker(lines[j]) else { break };
            if o != ordered || m != mark {
                break;
            }
            // the item's first line, then lines indented to its content
            let first_line = lines[j];
            let mut body = vec![if col <= first_line.len() { first_line[col..].to_string() } else { String::new() }];
            j += 1;
            while j < to {
                let l = lines[j];
                if is_blank(l) {
                    // a blank line ends an item that started empty
                    if body.len() == 1 && body[0].trim().is_empty() {
                        break;
                    }
                    body.push(String::new());
                    j += 1;
                    continue;
                }
                if indent(l) >= col {
                    body.push(l[col..].to_string());
                } else if body.last().is_some_and(|b| !b.is_empty()) && !self.interrupts(l) && list_marker(l).is_none() {
                    // a lazy paragraph line
                    body.push(l.trim_start().to_string());
                } else {
                    break;
                }
                j += 1;
            }
            // blank lines at the end belong between items
            let mut trailing = 0;
            while body.len() > 1 && body.last().is_some_and(|b| b.is_empty()) {
                body.pop();
                trailing += 1;
            }
            let next_is_item = j < to && list_marker(lines[j]).is_some_and(|(o, _, m, _)| o == ordered && m == mark);
            if trailing > 0 && next_is_item {
                gap_between = true;
            }
            items.push(body);
            if trailing > 0 && !next_is_item {
                // the blank lines after the list are not part of it
                j -= trailing;
                break;
            }
        }
        let mut tight = !gap_between;
        let items = items
            .into_iter()
            .map(|body| {
                let mut refs: Vec<&str> = body.iter().map(String::as_str).collect();
                // a task item: [ ] or [x] at the start
                let mut task = None;
                let first = refs[0];
                let fixed;
                if first.len() >= 3 && (first.starts_with("[ ]") || first.starts_with("[x]") || first.starts_with("[X]")) && (first.len() == 3 || first.as_bytes()[3] == b' ') {
                    task = Some(&first[1..2] != " ");
                    fixed = first[3..].trim_start().to_string();
                    refs[0] = &fixed;
                }
                // loose when a blank line stands between two blocks of the item
                let mut blocks = Vec::new();
                let mut last_end = None;
                Parser { lines: &refs, depth: self.depth + 1 }.blocks(0, refs.len(), &mut |b, from, end| {
                    if last_end.is_some_and(|e| from > e) {
                        tight = false;
                    }
                    last_end = Some(end);
                    blocks.push(b);
                });
                Item { task, blocks }
            })
            .collect();
        (Block::List { ordered, start, tight, items }, j)
    }
}
