//! Changes to markup text that keep the rest of the file as it is.
//!
//! A [`Src`] is the text of one markup file with its parse (byte spans of
//! every element and attribute). Each function here makes a [`TextEdit`]:
//! a range of bytes and the text that takes its place. Nothing outside
//! the range changes, so comments, blank lines and the author's layout
//! stay. New elements are indented like the elements beside them.

use rf_markup::{AttrValue, DocSpans, Document, NodeKind, ParseOptions};
use std::ops::Range;

/// Put `text` in place of the bytes `range` of a source text.
#[derive(Clone, Debug, PartialEq)]
pub struct TextEdit {
    pub range: Range<usize>,
    pub text: String,
}

/// `text` with the edits done. They must not overlap.
pub fn apply(text: &str, mut edits: Vec<TextEdit>) -> String {
    edits.sort_by_key(|e| (e.range.start, e.range.end));
    let mut out = String::with_capacity(text.len() + edits.iter().map(|e| e.text.len()).sum::<usize>());
    let mut at = 0;
    for e in edits {
        debug_assert!(e.range.start >= at, "text edits overlap");
        out.push_str(&text[at..e.range.start.max(at)]);
        out.push_str(&e.text);
        at = e.range.end.max(at);
    }
    out.push_str(&text[at..]);
    out
}

/// Where a new node goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Before this node, as its sibling.
    Before(usize),
    /// As the last child of this element.
    Append(usize),
}

/// The text of one markup file and its parse.
pub struct Src {
    pub text: String,
    pub doc: Document,
}

fn is_blank(s: &str) -> bool {
    s.bytes().all(|b| b == b' ' || b == b'\t' || b == b'\r')
}

/// `&`, `<` and the quote in use, written as entities.
pub fn escape_attr(value: &str, quote: char) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' if quote == '"' => out.push_str("&quot;"),
            '\'' if quote == '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Text between tags: `&`, `<` and `>` written as entities.
pub fn escape_text(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// `snippet` with `indent` put before every line but the first.
pub fn indent(snippet: &str, indent: &str) -> String {
    let mut out = String::with_capacity(snippet.len());
    for (k, line) in snippet.split('\n').enumerate() {
        if k > 0 {
            out.push('\n');
            if !is_blank(line) {
                out.push_str(indent);
            }
        }
        out.push_str(line);
    }
    out
}

/// Take `base` away from the start of every line but the first: the text
/// of an element as if it stood at the left edge.
fn dedent(text: &str, base: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (k, line) in text.split('\n').enumerate() {
        if k > 0 {
            out.push('\n');
        }
        out.push_str(if k > 0 { line.strip_prefix(base).unwrap_or(line.trim_start_matches([' ', '\t'])) } else { line });
    }
    out
}

impl Src {
    /// Parse `text`. The error is the parser's first problem.
    pub fn parse(text: String) -> Result<Src, String> {
        match rf_markup::parse_document_with(&text, ParseOptions { spans: true, html: false, bindings: false, values: None, defer_flow: false }) {
            Ok(doc) => Ok(Src { text, doc }),
            Err(d) => Err(d.first().map(|d| d.to_string()).unwrap_or_else(|| "the markup does not parse".into())),
        }
    }

    fn spans(&self) -> &DocSpans {
        self.doc.spans.as_deref().expect("parsed with spans")
    }

    /// The bytes of node `i`.
    pub fn range(&self, i: usize) -> Range<usize> {
        self.spans().nodes[i].node.range()
    }

    fn open(&self, i: usize) -> Range<usize> {
        self.spans().nodes[i].open.range()
    }

    pub fn tag(&self, i: usize) -> &str {
        self.doc.nodes[i].tag().unwrap_or("")
    }

    /// White space between two elements: the parser keeps it as a text
    /// node of one space. It is no node for the editor (it comes and goes
    /// with the layout of the text).
    fn is_space(&self, i: usize) -> bool {
        self.doc.nodes[i].text().is_some_and(|t| t.trim().is_empty())
    }

    /// The children of node `i`, without white space between elements.
    pub fn kids(&self, i: usize) -> Vec<usize> {
        self.doc.nodes[i].children.iter().copied().filter(|&c| !self.is_space(c)).collect()
    }

    /// The nodes in document order (parents before their children).
    pub fn order(&self) -> Vec<usize> {
        let mut out = Vec::with_capacity(self.doc.nodes.len());
        for &r in self.doc.roots.iter().filter(|&&r| !self.is_space(r)) {
            out.extend(self.subtree(r));
        }
        out
    }

    /// Node `i` and everything inside it, in document order.
    pub fn subtree(&self, i: usize) -> Vec<usize> {
        let (mut out, mut stack) = (Vec::new(), vec![i]);
        while let Some(n) = stack.pop() {
            out.push(n);
            stack.extend(self.kids(n).into_iter().rev());
        }
        out
    }

    /// The node at byte `start` (where its span begins).
    pub fn node_at(&self, start: u32) -> Option<usize> {
        self.spans().nodes.iter().position(|n| n.node.start == start && !n.node.is_empty())
    }

    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |i| i + 1)
    }

    /// Only white space stands before byte `at` on its line.
    fn starts_line(&self, at: usize) -> bool {
        is_blank(&self.text[self.line_start(at)..at])
    }

    /// The white space at the start of the line of byte `at`.
    pub fn indent_at(&self, at: usize) -> &str {
        let line = &self.text[self.line_start(at)..];
        &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
    }

    /// When only white space follows byte `at` on its line: the start of
    /// the next line.
    fn ends_line(&self, at: usize) -> Option<usize> {
        let rest = &self.text[at..];
        let end = rest.find('\n').map_or(rest.len(), |i| i + 1);
        is_blank(rest[..end].trim_end_matches('\n')).then_some(at + end)
    }

    /// One step of indentation as this file writes it (two spaces when it
    /// cannot be told).
    pub fn unit(&self) -> String {
        for (i, n) in self.doc.nodes.iter().enumerate() {
            let Some(p) = n.parent else { continue };
            let (a, b) = (self.range(i).start, self.range(p).start);
            if self.starts_line(a) && self.starts_line(b) {
                let (child, parent) = (self.indent_at(a), self.indent_at(b));
                if let Some(step) = child.strip_prefix(parent).filter(|s| !s.is_empty()) {
                    return step.to_string();
                }
            }
        }
        "  ".into()
    }

    fn self_closing(&self, i: usize) -> bool {
        self.open(i) == self.range(i) && self.text[self.open(i)].ends_with("/>")
    }

    /// Where the end tag of element `i` begins.
    fn close_start(&self, i: usize) -> usize {
        let r = self.range(i);
        self.text[r.clone()].rfind("</").map_or(r.end, |k| r.start + k)
    }

    /// The text of the sibling nodes `first..=last` as if it stood at the
    /// left edge: lines after the first keep only their own indentation.
    pub fn node_text(&self, first: usize, last: usize) -> String {
        let (a, b) = (self.range(first).start, self.range(last).end);
        let base = if self.starts_line(a) { self.indent_at(a) } else { "" };
        dedent(&self.text[a..b], base)
    }

    /// Take the sibling nodes `first..=last` out. Elements that have
    /// their lines to themselves take the lines with them.
    pub fn remove(&self, first: usize, last: usize) -> TextEdit {
        let (a, b) = (self.range(first).start, self.range(last).end);
        match (self.starts_line(a), self.ends_line(b)) {
            (true, Some(end)) => TextEdit { range: self.line_start(a)..end, text: String::new() },
            _ => TextEdit { range: a..b, text: String::new() },
        }
    }

    /// Put `snippet` (text as [`Src::node_text`] gives it) at `place`,
    /// indented like the nodes beside it.
    pub fn insert(&self, place: Place, snippet: &str) -> TextEdit {
        let at = |pos: usize, text: String| TextEdit { range: pos..pos, text };
        match place {
            Place::Before(s) => {
                let a = self.range(s).start;
                if self.starts_line(a) {
                    let ind = self.indent_at(a);
                    at(self.line_start(a), format!("{ind}{}\n", indent(snippet, ind)))
                } else {
                    at(a, snippet.to_string())
                }
            }
            Place::Append(p) => {
                let open = self.open(p);
                let own_line = self.starts_line(open.start);
                let ind_p = self.indent_at(open.start).to_string();
                let inner = format!("{ind_p}{}", self.unit());
                let tag = self.tag(p);
                if self.self_closing(p) {
                    let cut = open.start + self.text[open.clone()].trim_end_matches("/>").trim_end().len();
                    let text = if own_line { format!(">\n{inner}{}\n{ind_p}</{tag}>", indent(snippet, &inner)) } else { format!(">{snippet}</{tag}>") };
                    return TextEdit { range: cut..open.end, text };
                }
                if let Some(&c) = self.kids(p).last() {
                    let r = self.range(c);
                    if self.starts_line(r.start) {
                        let ind = self.indent_at(r.start);
                        return at(r.end, format!("\n{ind}{}", indent(snippet, ind)));
                    }
                    return at(r.end, snippet.to_string());
                }
                let close = self.close_start(p);
                if !own_line {
                    return at(close, snippet.to_string());
                }
                if self.text[open.end..close].trim().is_empty() {
                    return TextEdit { range: open.end..close, text: format!("\n{inner}{}\n{ind_p}", indent(snippet, &inner)) };
                }
                // (a comment is inside: the new node goes before the end tag)
                if self.starts_line(close) {
                    at(self.line_start(close), format!("{inner}{}\n", indent(snippet, &inner)))
                } else {
                    at(close, snippet.to_string())
                }
            }
        }
    }

    /// Put `snippet` on a line of its own right after the start tag of
    /// element `p`: before its first child and the comments above it.
    pub fn insert_first(&self, p: usize, snippet: &str) -> TextEdit {
        let open = self.open(p);
        match (self.starts_line(open.start), self.ends_line(open.end), self.kids(p).first()) {
            (true, Some(next), Some(_)) => {
                let inner = format!("{}{}", self.indent_at(open.start), self.unit());
                TextEdit { range: next..next, text: format!("{inner}{}\n", indent(snippet, &inner)) }
            }
            (_, _, Some(&first)) => self.insert(Place::Before(first), snippet),
            _ => self.insert(Place::Append(p), snippet),
        }
    }

    /// Put the sibling nodes `first..=last` inside a new element: `open`
    /// is its start tag (`<box class="row">`), `close` its end tag.
    pub fn wrap(&self, first: usize, last: usize, open: &str, close: &str) -> TextEdit {
        let (a, b) = (self.range(first).start, self.range(last).end);
        if self.starts_line(a) && self.ends_line(b).is_some() {
            let ind = self.indent_at(a);
            let inner = format!("{ind}{}", self.unit());
            return TextEdit { range: a..b, text: format!("{open}\n{inner}{}\n{ind}{close}", indent(&self.node_text(first, last), &inner)) };
        }
        TextEdit { range: a..b, text: format!("{open}{}{close}", &self.text[a..b]) }
    }

    /// Put what is inside element `i` in its place. `None`: it is empty.
    pub fn unwrap(&self, i: usize) -> Option<TextEdit> {
        let children = self.kids(i);
        let (first, last) = (*children.first()?, *children.last()?);
        let r = self.range(i);
        let inner = self.node_text(first, last);
        let text = if self.starts_line(r.start) { indent(&inner, self.indent_at(r.start)) } else { inner };
        Some(TextEdit { range: r, text })
    }

    /// The index of attribute `name` of element `i`, its value and its span.
    fn attr(&self, i: usize, name: &str) -> Option<(&AttrValue, rf_markup::AttrSpan)> {
        let NodeKind::Element { attrs, .. } = &self.doc.nodes[i].kind else { return None };
        let k = attrs.iter().position(|a| a.name == name)?;
        Some((&attrs[k].value, *self.spans().attrs_of(i).get(k)?))
    }

    /// The value of attribute `name` of element `i` as written (a flag is `true`).
    pub fn attr_value(&self, i: usize, name: &str) -> Option<String> {
        match self.attr(i, name)?.0 {
            AttrValue::String(s) => Some(s.clone()),
            AttrValue::Flag => Some("true".into()),
            AttrValue::Binding(b) => Some(format!("{{{b}}}")),
        }
    }

    /// Set attribute `name` of element `i` to `value`, or take it away
    /// (`None`). An attribute that is there keeps its place and quotes; a
    /// new one comes after the last. `None`: nothing to change.
    pub fn set_attr(&self, i: usize, name: &str, value: Option<&str>) -> Option<TextEdit> {
        let found = self.attr(i, name);
        match (found, value) {
            (None, None) => None,
            (Some((_, span)), None) => {
                // with the white space before it
                let before = self.text[..span.attr.start as usize].trim_end().len();
                Some(TextEdit { range: before..span.attr.end as usize, text: String::new() })
            }
            (Some((AttrValue::String(old), span)), Some(v)) => {
                if old == v {
                    return None;
                }
                let quote = self.text[..span.value.start as usize].chars().next_back().filter(|c| *c == '\'').unwrap_or('"');
                Some(TextEdit { range: span.value.range(), text: escape_attr(v, quote) })
            }
            (Some((_, span)), Some(v)) => Some(TextEdit { range: span.attr.range(), text: format!("{name}=\"{}\"", escape_attr(v, '"')) }),
            (None, Some(v)) => {
                let open = self.open(i);
                let at = self.spans().attrs_of(i).last().map_or(open.start + 1 + self.tag(i).len(), |a| a.attr.end as usize);
                Some(TextEdit { range: at..at, text: format!(" {name}=\"{}\"", escape_attr(v, '"')) })
            }
        }
    }

    /// Set one declaration in the `style` attribute of element `i`, or
    /// take it away (`None`). Only that declaration's bytes change. A
    /// property that the element has as an attribute of its own is
    /// changed there.
    pub fn set_style(&self, i: usize, prop: &str, value: Option<&str>) -> Option<TextEdit> {
        let Some((AttrValue::String(_), span)) = self.attr(i, "style") else {
            if self.attr(i, prop).is_some() {
                return self.set_attr(i, prop, value);
            }
            return self.set_attr(i, "style", Some(&format!("{prop}: {}", value?)));
        };
        let range = span.value.range();
        let raw = &self.text[range.clone()];
        // the declarations as written, with their byte ranges
        let mut at = range.start;
        for piece in raw.split_inclusive(';') {
            let (start, end) = (at, at + piece.len());
            at = end;
            let body = piece.trim_end_matches(';');
            let Some((name, old)) = body.split_once(':') else { continue };
            if name.trim() != prop {
                continue;
            }
            return match value {
                Some(v) => {
                    let lead = old.len() - old.trim_start().len();
                    let from = start + name.len() + 1 + lead;
                    (old.trim() != v).then(|| TextEdit { range: from..from + old.trim().len(), text: escape_attr(v, '"') })
                }
                None => {
                    let rest: String = format!("{}{}", &self.text[range.start..start], self.text[end..range.end].trim_start());
                    let rest = rest.trim().trim_end_matches(';').trim_end();
                    if rest.is_empty() { self.set_attr(i, "style", None) } else { Some(TextEdit { range: range.clone(), text: rest.to_string() }) }
                }
            };
        }
        if self.attr(i, prop).is_some() {
            return self.set_attr(i, prop, value);
        }
        let v = value?;
        let kept = raw.trim_end().trim_end_matches(';').trim_end();
        let v = escape_attr(v, '"');
        let text = if kept.is_empty() { format!("{prop}: {v}") } else { format!("; {prop}: {v}") };
        Some(TextEdit { range: range.start + kept.len()..range.end, text })
    }

    /// Set the text inside element `i`: its one text child is changed, an
    /// empty element gets the text. `None`: the element has other content
    /// (set the `text` attribute instead).
    pub fn set_text(&self, i: usize, text: &str) -> Option<TextEdit> {
        let children = self.kids(i);
        let escaped = escape_text(text);
        match children.as_slice() {
            [c] if self.doc.nodes[*c].text().is_some() => Some(TextEdit { range: self.range(*c), text: escaped }),
            [] if self.self_closing(i) => {
                let open = self.open(i);
                let cut = open.start + self.text[open.clone()].trim_end_matches("/>").trim_end().len();
                Some(TextEdit { range: cut..open.end, text: format!(">{escaped}</{}>", self.tag(i)) })
            }
            [] => Some(TextEdit { range: self.open(i).end..self.close_start(i), text: escaped }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "<box id=\"root\">\n  <!-- the bar -->\n  <box class=\"bar\" style=\"gap: 4; padding: 8\">\n    <text>One</text>\n    <text id='two'>Two</text>\n  </box>\n  <button on-click=\"go\"/>\n</box>\n";

    fn src() -> Src {
        Src::parse(PAGE.into()).unwrap()
    }

    fn find(s: &Src, what: &str) -> usize {
        s.node_at(s.text.find(what).unwrap() as u32).unwrap()
    }

    fn edit(s: &Src, e: TextEdit) -> String {
        apply(&s.text, vec![e])
    }

    #[test]
    fn an_attribute_changes_only_its_own_bytes() {
        let s = src();
        let bar = find(&s, "<box class");
        assert_eq!(edit(&s, s.set_attr(bar, "class", Some("bar wide")).unwrap()), PAGE.replace("class=\"bar\"", "class=\"bar wide\""));
        assert_eq!(edit(&s, s.set_attr(bar, "id", Some("a\"b")).unwrap()), PAGE.replace("padding: 8\"", "padding: 8\" id=\"a&quot;b\""));
        assert_eq!(edit(&s, s.set_attr(bar, "class", None).unwrap()), PAGE.replace(" class=\"bar\"", ""));
        let two = find(&s, "<text id");
        assert_eq!(edit(&s, s.set_attr(two, "id", Some("it's")).unwrap()), PAGE.replace("'two'", "'it&#39;s'"));
        assert!(s.set_attr(bar, "class", Some("bar")).is_none());
        let button = find(&s, "<button");
        assert_eq!(edit(&s, s.set_attr(button, "label", Some("Go")).unwrap()), PAGE.replace("\"go\"/>", "\"go\" label=\"Go\"/>"));
    }

    #[test]
    fn a_style_declaration_changes_alone() {
        let s = src();
        let bar = find(&s, "<box class");
        assert_eq!(edit(&s, s.set_style(bar, "gap", Some("12")).unwrap()), PAGE.replace("gap: 4", "gap: 12"));
        assert_eq!(edit(&s, s.set_style(bar, "width", Some("100")).unwrap()), PAGE.replace("padding: 8", "padding: 8; width: 100"));
        assert_eq!(edit(&s, s.set_style(bar, "gap", None).unwrap()), PAGE.replace("gap: 4; ", ""));
        assert_eq!(edit(&s, s.set_style(bar, "padding", None).unwrap()), PAGE.replace("gap: 4; padding: 8", "gap: 4"));
        let button = find(&s, "<button");
        assert_eq!(edit(&s, s.set_style(button, "width", Some("80")).unwrap()), PAGE.replace("\"go\"/>", "\"go\" style=\"width: 80\"/>"));
    }

    #[test]
    fn remove_takes_the_lines() {
        let s = src();
        let two = find(&s, "<text id");
        assert_eq!(edit(&s, s.remove(two, two)), PAGE.replace("    <text id='two'>Two</text>\n", ""));
    }

    #[test]
    fn insert_is_indented_like_its_siblings() {
        let s = src();
        let (bar, two, button) = (find(&s, "<box class"), find(&s, "<text id"), find(&s, "<button"));
        assert_eq!(edit(&s, s.insert(Place::Before(two), "<box>\n  <text>New</text>\n</box>")), PAGE.replace("    <text id", "    <box>\n      <text>New</text>\n    </box>\n    <text id"));
        assert_eq!(edit(&s, s.insert(Place::Append(bar), "<text>End</text>")), PAGE.replace("Two</text>\n", "Two</text>\n    <text>End</text>\n"));
        assert_eq!(edit(&s, s.insert(Place::Append(button), "<text>Go</text>")), PAGE.replace("<button on-click=\"go\"/>", "<button on-click=\"go\">\n    <text>Go</text>\n  </button>"));
    }

    #[test]
    fn wrap_and_unwrap_are_each_others_reverse() {
        let s = src();
        let bar = find(&s, "<box class");
        let wrapped = edit(&s, s.wrap(bar, bar, "<box class=\"row\">", "</box>"));
        assert!(wrapped.contains("  <box class=\"row\">\n    <box class=\"bar\" style=\"gap: 4; padding: 8\">\n      <text>One</text>"), "{wrapped}");
        let w = Src::parse(wrapped).unwrap();
        let row = find(&w, "<box class=\"row\"");
        assert_eq!(edit(&w, w.unwrap(row).unwrap()), PAGE);
    }

    #[test]
    fn text_inside_an_element() {
        let s = src();
        let (one, button) = (find(&s, "<text>One"), find(&s, "<button"));
        assert_eq!(edit(&s, s.set_text(one, "1 < 2").unwrap()), PAGE.replace("One", "1 &lt; 2"));
        assert_eq!(edit(&s, s.set_text(button, "Go").unwrap()), PAGE.replace("\"go\"/>", "\"go\">Go</button>"));
    }

    #[test]
    fn subtree_is_in_document_order() {
        let s = src();
        let order = s.order();
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
        assert_eq!(order.len(), 7, "white space between elements is no node");
    }
}
