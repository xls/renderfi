//! HTML output in the form of the CommonMark spec, to check the parser
//! against the spec's examples (and to export a document).

use crate::block::{Align, Block, TopBlock};
use crate::inline::{self, Inline};

/// The document as HTML, written like the CommonMark reference.
pub fn to_html(blocks: &[TopBlock]) -> String {
    let mut out = String::new();
    for b in blocks {
        block(&b.block, &mut out, false);
    }
    out
}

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

/// `tight`: paragraphs in a tight list item have no `<p>`.
fn block(b: &Block, out: &mut String, tight: bool) {
    match b {
        Block::Heading { level, text } => {
            out.push_str(&format!("<h{level}>"));
            inlines(&inline::parse(text), out);
            out.push_str(&format!("</h{level}>\n"));
        }
        Block::Paragraph(text) if tight => inlines(&inline::parse(text), out),
        Block::Paragraph(text) => {
            out.push_str("<p>");
            inlines(&inline::parse(text), out);
            out.push_str("</p>\n");
        }
        Block::Code { lang, text } => {
            out.push_str("<pre><code");
            if !lang.is_empty() {
                out.push_str(" class=\"language-");
                escape(lang, out);
                out.push('"');
            }
            out.push('>');
            escape(text, out);
            out.push_str("</code></pre>\n");
        }
        Block::Math(tex) => {
            out.push_str("<p>");
            inlines(&[Inline::Math { tex: tex.clone(), display: true }], out);
            out.push_str("</p>\n");
        }
        Block::Quote(inner) => {
            out.push_str("<blockquote>\n");
            for b in inner {
                block(b, out, false);
            }
            out.push_str("</blockquote>\n");
        }
        Block::List { ordered, start, tight, items } => {
            match (ordered, start) {
                (true, 1) => out.push_str("<ol>\n"),
                (true, n) => out.push_str(&format!("<ol start=\"{n}\">\n")),
                _ => out.push_str("<ul>\n"),
            }
            for item in items {
                out.push_str("<li>");
                if let Some(done) = item.task {
                    out.push_str(if done { "<input checked=\"\" disabled=\"\" type=\"checkbox\"> " } else { "<input disabled=\"\" type=\"checkbox\"> " });
                }
                for b in &item.blocks {
                    // a block starts on a new line, except a tight item's text
                    if !(*tight && matches!(b, Block::Paragraph(_))) && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    block(b, out, *tight);
                }
                out.push_str("</li>\n");
            }
            out.push_str(if *ordered { "</ol>\n" } else { "</ul>\n" });
        }
        Block::Table { align, head, rows } => {
            let cell = |tag: &str, a: Align, text: &str, out: &mut String| {
                out.push('<');
                out.push_str(tag);
                match a {
                    Align::Left => out.push_str(" align=\"left\""),
                    Align::Center => out.push_str(" align=\"center\""),
                    Align::Right => out.push_str(" align=\"right\""),
                    Align::None => {}
                }
                out.push('>');
                inlines(&inline::parse(text), out);
                out.push_str(&format!("</{tag}>\n"));
            };
            out.push_str("<table>\n<thead>\n<tr>\n");
            for (k, h) in head.iter().enumerate() {
                cell("th", align[k], h, out);
            }
            out.push_str("</tr>\n</thead>\n");
            if !rows.is_empty() {
                out.push_str("<tbody>\n");
                for r in rows {
                    out.push_str("<tr>\n");
                    for (k, c) in r.iter().enumerate() {
                        cell("td", align[k], c, out);
                    }
                    out.push_str("</tr>\n");
                }
                out.push_str("</tbody>\n");
            }
            out.push_str("</table>\n");
        }
        Block::Rule => out.push_str("<hr />\n"),
    }
}

fn inlines(list: &[Inline], out: &mut String) {
    for i in list {
        match i {
            Inline::Text(t) => escape(t, out),
            // as pandoc writes math for MathJax and KaTeX
            Inline::Math { tex, display } => {
                let (class, open, close) = if *display { ("display", "\\[", "\\]") } else { ("inline", "\\(", "\\)") };
                out.push_str(&format!("<span class=\"math {class}\">{open}"));
                escape(tex, out);
                out.push_str(&format!("{close}</span>"));
            }
            Inline::Code(t) => {
                out.push_str("<code>");
                escape(t, out);
                out.push_str("</code>");
            }
            Inline::Emph(c) => wrap("em", c, out),
            Inline::Strong(c) => wrap("strong", c, out),
            Inline::Strike(c) => wrap("del", c, out),
            Inline::Link { href, title, children } => {
                out.push_str("<a href=\"");
                escape(&url(href), out);
                out.push('"');
                if !title.is_empty() {
                    out.push_str(" title=\"");
                    escape(title, out);
                    out.push('"');
                }
                out.push('>');
                inlines(children, out);
                out.push_str("</a>");
            }
            Inline::Image { src, alt, title } => {
                out.push_str("<img src=\"");
                escape(&url(src), out);
                out.push_str("\" alt=\"");
                escape(alt, out);
                out.push('"');
                if !title.is_empty() {
                    out.push_str(" title=\"");
                    escape(title, out);
                    out.push('"');
                }
                out.push_str(" />");
            }
            Inline::Break => out.push_str("<br />\n"),
            Inline::SoftBreak => out.push('\n'),
        }
    }
}

fn wrap(tag: &str, c: &[Inline], out: &mut String) {
    out.push_str(&format!("<{tag}>"));
    inlines(c, out);
    out.push_str(&format!("</{tag}>"));
}

/// Percent-encode what may not stand in a URL (spaces, non-ASCII), like the reference.
fn url(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
