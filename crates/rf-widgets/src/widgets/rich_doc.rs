//! Markdown-like doc text as rich text nodes, for the docs of the native
//! popups (a completion item's doc, signature help, a tooltip).
//!
//! Small on purpose: paragraphs (each line is one: the docs of the
//! widgets and of language servers break their lines where they mean it),
//! headings (`#`), list items (`-`, `*`, `1.`), code blocks (```), and in
//! a line code spans, **bold**, *italic* or _italic_ and [links](url) (the
//! text shows; links are not followed). Each block is a `text` node, each
//! piece a `span`, `b`, `i` or `code` inside it.

use crate::tree::children;
use renderfi::{Error, NodeId, Ui, atoms};

/// A piece of a line.
#[derive(Debug, PartialEq)]
enum Piece<'a> {
    Plain(&'a str),
    Code(&'a str),
    Bold(&'a str),
    Italic(&'a str),
    Link(&'a str),
}

/// The pieces of one paragraph's text.
fn pieces(t: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let (mut i, mut plain) = (0, 0);
    let b = t.as_bytes();
    let word_start = |i: usize| i == 0 || !(b[i - 1] as char).is_alphanumeric();
    while i < b.len() {
        let rest = &t[i..];
        let found = if let Some(r) = rest.strip_prefix('`') {
            r.find('`').map(|k| (Piece::Code(&r[..k]), k + 2))
        } else if let Some(r) = rest.strip_prefix("**") {
            r.find("**").filter(|&k| k > 0).map(|k| (Piece::Bold(&r[..k]), k + 4))
        } else if (rest.starts_with('*') || rest.starts_with('_')) && word_start(i) && rest.len() > 1 && !rest[1..].starts_with(' ') {
            let c = &rest[..1];
            rest[1..].find(c).filter(|&k| k > 0).map(|k| (Piece::Italic(&rest[1..1 + k]), k + 2))
        } else if rest.starts_with('[') {
            rest.find("](").and_then(|m| rest[m..].find(')').map(|e| (Piece::Link(&rest[1..m]), m + e + 1)))
        } else {
            None
        };
        match found {
            Some((p, len)) => {
                if plain < i {
                    out.push(Piece::Plain(&t[plain..i]));
                }
                out.push(p);
                i += len;
                plain = i;
            }
            None => i += rest.chars().next().map_or(1, char::len_utf8),
        }
    }
    if plain < t.len() {
        out.push(Piece::Plain(&t[plain..]));
    }
    out
}

/// A block of the doc: its kind and its text.
#[derive(Debug, PartialEq)]
enum Block {
    Para(String),
    Heading(String),
    Item(String),
    Code(String),
}

fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut para = String::new();
    let mut code: Option<String> = None;
    let flush = |para: &mut String, out: &mut Vec<Block>| {
        if !para.is_empty() {
            out.push(Block::Para(std::mem::take(para)));
        }
    };
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            match code.take() {
                Some(c) => out.push(Block::Code(c.trim_end_matches('\n').to_string())),
                None => {
                    flush(&mut para, &mut out);
                    code = Some(String::new());
                }
            }
            continue;
        }
        if let Some(c) = &mut code {
            c.push_str(line);
            c.push('\n');
            continue;
        }
        if t.is_empty() {
            flush(&mut para, &mut out);
        } else if let Some(h) = t.strip_prefix('#') {
            flush(&mut para, &mut out);
            out.push(Block::Heading(h.trim_start_matches('#').trim().to_string()));
        } else if let Some(item) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            flush(&mut para, &mut out);
            out.push(Block::Item(format!("• {}", item.trim())));
        } else if t.split_once(". ").is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
            flush(&mut para, &mut out);
            out.push(Block::Item(t.to_string()));
        } else {
            flush(&mut para, &mut out);
            para.push_str(t);
        }
    }
    if let Some(c) = code {
        out.push(Block::Code(c.trim_end_matches('\n').to_string()));
    }
    flush(&mut para, &mut out);
    out
}

/// Put `text` into `parent` as rich text blocks (what was in it goes).
pub(crate) fn fill(ui: &mut Ui, parent: NodeId, text: &str) -> Result<(), Error> {
    for c in children(ui, parent).to_vec() {
        ui.destroy(c)?;
    }
    for block in blocks(text) {
        let (ty, class, t) = match &block {
            Block::Para(t) => ("native-popup-para", "", t.as_str()),
            Block::Heading(t) => ("native-popup-para", "heading", t.as_str()),
            Block::Item(t) => ("native-popup-para", "item", t.as_str()),
            Block::Code(t) => ("native-popup-code", "", t.as_str()),
        };
        let node = ui.add(Some(parent), ty, "")?;
        if !class.is_empty() {
            ui.set(node, atoms::CLASS, class)?;
        }
        if matches!(block, Block::Code(_)) {
            ui.set(node, atoms::TEXT, t)?;
            continue;
        }
        for p in pieces(t) {
            let (ty, s, link) = match p {
                Piece::Plain(s) => ("span", s, false),
                Piece::Code(s) => ("code", s, false),
                Piece::Bold(s) => ("b", s, false),
                Piece::Italic(s) => ("i", s, false),
                Piece::Link(s) => ("span", s, true),
            };
            let n = ui.add(Some(node), ty, "")?;
            ui.set(n, atoms::TEXT, s)?;
            if link {
                ui.set(n, atoms::CLASS, "link")?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_pieces() {
        use Piece::*;
        assert_eq!(pieces("a `b` **c** *d* e_f [g](h) i"), vec![Plain("a "), Code("b"), Plain(" "), Bold("c"), Plain(" "), Italic("d"), Plain(" e_f "), Link("g"), Plain(" i")]);
        assert_eq!(pieces("2 * 3 * 4"), vec![Plain("2 * 3 * 4")]);
        assert_eq!(pieces("`open"), vec![Plain("`open")]);
    }

    #[test]
    fn block_kinds() {
        let b = blocks("# Title\nsome\ntext\n\n- one\n- two\n```\nlet x = 1;\n```\n1. first");
        assert_eq!(
            b,
            vec![
                Block::Heading("Title".into()),
                Block::Para("some".into()),
                Block::Para("text".into()),
                Block::Item("• one".into()),
                Block::Item("• two".into()),
                Block::Code("let x = 1;".into()),
                Block::Item("1. first".into())
            ]
        );
    }
}
