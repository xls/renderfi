//! A small reader for the HTML that a browser writes (`outerHTML` of a
//! captured element): elements, attributes, text and comments. It is not a
//! full HTML parser. The input is what Chromium serializes, so tags are
//! well nested, attribute values are quoted, and void elements have no end
//! tag. A stray end tag is skipped, and an element that is not closed ends
//! with its parent.

/// One node of the captured tree.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Element(Element),
    /// Text, with the entities decoded.
    Text(String),
    Comment(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub tag: String,
    /// In the order of the markup, values decoded.
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    /// The element's number in document order (0 is the first element of
    /// the input). The box file of a capture lists elements in this order.
    pub index: usize,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// The class names, in their order.
    pub fn classes(&self) -> Vec<&str> {
        self.attr("class").map(|c| c.split_whitespace().collect()).unwrap_or_default()
    }

    /// `tag.class.class`, the way a path names a node.
    pub fn signature(&self) -> String {
        let mut s = self.tag.clone();
        for c in self.classes() {
            s.push('.');
            s.push_str(c);
        }
        s
    }

    /// The child elements, without text and comments.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| if let Node::Element(e) = n { Some(e) } else { None })
    }

    /// All the text inside, as one string with white space collapsed.
    pub fn text_content(&self) -> String {
        let mut out = String::new();
        collect_text(&self.children, &mut out);
        collapse(&out)
    }
}

fn collect_text(nodes: &[Node], out: &mut String) {
    for n in nodes {
        match n {
            Node::Text(t) => out.push_str(t),
            Node::Element(e) => collect_text(&e.children, out),
            Node::Comment(_) => {}
        }
    }
}

/// Runs of white space become one space; the ends are trimmed.
pub fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Elements that have no end tag in HTML.
pub const VOID: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

/// Elements whose text is not markup.
const RAW: [&str; 4] = ["script", "style", "textarea", "title"];

/// Reads the nodes of an HTML fragment.
pub fn parse(src: &str) -> Vec<Node> {
    let mut p = Parser { src, at: 0, next_index: 0 };
    let (nodes, _) = p.nodes(None);
    nodes
}

struct Parser<'a> {
    src: &'a str,
    at: usize,
    next_index: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.src[self.at..]
    }

    /// Nodes until the end tag of `open` (or the end of the input). The
    /// second value is the name of an end tag that closed an outer element
    /// (it is not eaten).
    fn nodes(&mut self, open: Option<&str>) -> (Vec<Node>, Option<String>) {
        let mut out: Vec<Node> = Vec::new();
        while self.at < self.src.len() {
            let rest = self.rest();
            if let Some(after) = rest.strip_prefix("<!--") {
                let end = after.find("-->").unwrap_or(after.len());
                out.push(Node::Comment(after[..end].to_string()));
                self.at += 4 + end + 3.min(after.len() - end);
            } else if rest.starts_with("<!") || rest.starts_with("<?") {
                // a doctype or a processing instruction
                self.at += rest.find('>').map(|i| i + 1).unwrap_or(rest.len());
            } else if let Some(after) = rest.strip_prefix("</") {
                let end = after.find('>').unwrap_or(after.len());
                let name = after[..end].trim().to_ascii_lowercase();
                if Some(name.as_str()) == open {
                    self.at += 2 + end + 1;
                    return (out, None);
                }
                // an end tag of an outer element: this one ends here
                return (out, Some(name));
            } else if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                let e = self.element();
                out.push(Node::Element(e));
            } else {
                let end = rest[1..].find('<').map(|i| i + 1).unwrap_or(rest.len());
                let text = decode(&rest[..end]);
                self.at += end;
                match out.last_mut() {
                    Some(Node::Text(t)) => t.push_str(&text),
                    _ => out.push(Node::Text(text)),
                }
            }
        }
        (out, None)
    }

    fn element(&mut self) -> Element {
        self.at += 1;
        let rest = self.rest();
        let name_end = rest.find(|c: char| c.is_whitespace() || c == '>' || c == '/').unwrap_or(rest.len());
        let tag = rest[..name_end].to_ascii_lowercase();
        self.at += name_end;
        let index = self.next_index;
        self.next_index += 1;
        let mut attrs = Vec::new();
        let mut self_closed = false;
        loop {
            let rest = self.rest();
            let skip = rest.len() - rest.trim_start().len();
            self.at += skip;
            let rest = self.rest();
            if rest.is_empty() {
                break;
            }
            if let Some(r) = rest.strip_prefix("/>") {
                let _ = r;
                self.at += 2;
                self_closed = true;
                break;
            }
            if rest.starts_with('>') {
                self.at += 1;
                break;
            }
            if rest.starts_with('/') {
                self.at += 1;
                continue;
            }
            let n_end = rest.find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/').unwrap_or(rest.len()).max(1);
            let name = rest[..n_end].to_string();
            self.at += n_end;
            let rest = self.rest();
            let trimmed = rest.trim_start();
            if let Some(v) = trimmed.strip_prefix('=') {
                let v = v.trim_start();
                self.at += rest.len() - v.len();
                let (value, used) = if let Some(q) = v.chars().next().filter(|c| *c == '"' || *c == '\'') {
                    let end = v[1..].find(q).map(|i| i + 1).unwrap_or(v.len());
                    (&v[1..end], (end + 1).min(v.len()))
                } else {
                    let end = v.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(v.len());
                    (&v[..end], end)
                };
                attrs.push((name, decode(value)));
                self.at += used;
            } else {
                attrs.push((name, String::new()));
            }
        }
        let mut children = Vec::new();
        if !self_closed && !VOID.contains(&tag.as_str()) {
            if RAW.contains(&tag.as_str()) {
                let close = format!("</{tag}");
                let rest = self.rest();
                let end = rest.to_ascii_lowercase().find(&close).unwrap_or(rest.len());
                if end > 0 {
                    children.push(Node::Text(if tag == "textarea" || tag == "title" { decode(&rest[..end]) } else { rest[..end].to_string() }));
                }
                self.at += end;
                let rest = self.rest();
                self.at += rest.find('>').map(|i| i + 1).unwrap_or(rest.len());
            } else {
                let (nodes, _outer) = self.nodes(Some(&tag));
                children = nodes;
            }
        }
        Element { tag, attrs, children, index }
    }
}

/// Decodes the character references of HTML that a browser writes, and a
/// few common named ones.
pub fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[1..].find(|c: char| c == ';' || c == '&' || c.is_whitespace() || c == '<').map(|e| e + 1);
        let Some(end) = end.filter(|&e| rest[e..].starts_with(';')) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let ch = if let Some(num) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            u32::from_str_radix(num, 16).ok().and_then(char::from_u32)
        } else if let Some(num) = name.strip_prefix('#') {
            num.parse::<u32>().ok().and_then(char::from_u32)
        } else {
            match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                "shy" => Some('\u{ad}'),
                "copy" => Some('©'),
                "reg" => Some('®'),
                "hellip" => Some('…'),
                "mdash" => Some('—'),
                "ndash" => Some('–'),
                "middot" => Some('·'),
                "times" => Some('×'),
                _ => None,
            }
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The text of a text node in RFML of the HTML preset. With `bindings` a
/// brace would start a binding, so it is written as a character reference.
pub fn escape_text(s: &str, bindings: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            '{' if bindings => out.push_str("&#123;"),
            '}' if bindings => out.push_str("&#125;"),
            c => out.push(c),
        }
    }
    out
}

/// The value of a quoted attribute.
pub fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            c => out.push(c),
        }
    }
    out
}

/// A simple CSS selector to pick the root of a capture: compound parts
/// (`tag`, `.class`, `#id`, `[attr]`, `[attr=value]`) joined by spaces
/// (descendant). The first element in document order that matches.
pub fn select<'a>(nodes: &'a [Node], selector: &str) -> Option<&'a Element> {
    let parts: Vec<Compound> = selector.split_whitespace().map(Compound::parse).collect();
    if parts.is_empty() {
        return None;
    }
    let mut chain: Vec<&Element> = Vec::new();
    find(nodes, &parts, &mut chain)
}

fn find<'a>(nodes: &'a [Node], parts: &[Compound], chain: &mut Vec<&'a Element>) -> Option<&'a Element> {
    for n in nodes {
        let Node::Element(e) = n else { continue };
        if parts.last().unwrap().matches(e) && ancestors_match(&parts[..parts.len() - 1], chain) {
            return Some(e);
        }
        chain.push(e);
        let found = find(&e.children, parts, chain);
        chain.pop();
        if found.is_some() {
            return found;
        }
    }
    None
}

fn ancestors_match(parts: &[Compound], chain: &[&Element]) -> bool {
    let mut i = chain.len();
    for part in parts.iter().rev() {
        loop {
            if i == 0 {
                return false;
            }
            i -= 1;
            if part.matches(chain[i]) {
                break;
            }
        }
    }
    true
}

struct Compound {
    tag: Option<String>,
    classes: Vec<String>,
    id: Option<String>,
    attrs: Vec<(String, Option<String>)>,
}

impl Compound {
    fn parse(s: &str) -> Compound {
        let mut c = Compound { tag: None, classes: Vec::new(), id: None, attrs: Vec::new() };
        let mut rest = s;
        let word_end = |r: &str| r.find(['.', '#', '[']).unwrap_or(r.len());
        let end = word_end(rest);
        if end > 0 {
            c.tag = Some(rest[..end].to_ascii_lowercase());
        }
        rest = &rest[end..];
        while !rest.is_empty() {
            let kind = rest.as_bytes()[0];
            rest = &rest[1..];
            if kind == b'[' {
                let end = rest.find(']').unwrap_or(rest.len());
                let inner = &rest[..end];
                rest = &rest[(end + 1).min(rest.len())..];
                match inner.split_once('=') {
                    Some((k, v)) => c.attrs.push((k.trim().to_string(), Some(v.trim().trim_matches(['"', '\'']).to_string()))),
                    None => c.attrs.push((inner.trim().to_string(), None)),
                }
                continue;
            }
            let end = word_end(rest);
            let word = rest[..end].to_string();
            rest = &rest[end..];
            if kind == b'.' {
                c.classes.push(word);
            } else {
                c.id = Some(word);
            }
        }
        c
    }

    fn matches(&self, e: &Element) -> bool {
        if self.tag.as_ref().is_some_and(|t| t != "*" && *t != e.tag) {
            return false;
        }
        let classes = e.classes();
        if !self.classes.iter().all(|c| classes.contains(&c.as_str())) {
            return false;
        }
        if self.id.as_ref().is_some_and(|id| e.attr("id") != Some(id.as_str())) {
            return false;
        }
        self.attrs.iter().all(|(k, v)| match (e.attr(k), v) {
            (Some(have), Some(want)) => have == want,
            (Some(_), None) => true,
            (None, _) => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_a_browser_writes() {
        let nodes = parse(r#"<div class="a b" data-x="1 &amp; 2"><input type="checkbox" checked=""><span>x &lt; y&nbsp;z</span><!-- c --><br></div>"#);
        let Node::Element(div) = &nodes[0] else { panic!() };
        assert_eq!(div.classes(), ["a", "b"]);
        assert_eq!(div.attr("data-x"), Some("1 & 2"));
        assert_eq!(div.children.len(), 4);
        let Node::Element(input) = &div.children[0] else { panic!() };
        assert_eq!(input.attr("checked"), Some(""));
        assert!(input.children.is_empty());
        let Node::Element(span) = &div.children[1] else { panic!() };
        assert_eq!(span.children, [Node::Text("x < y\u{a0}z".into())]);
        assert_eq!(span.index, 2);
    }

    #[test]
    fn svg_children_close_as_written() {
        let nodes = parse(r#"<svg viewBox="0 0 2 2"><path d="M0 0"></path></svg><b>t</b>"#);
        assert_eq!(nodes.len(), 2);
        let Node::Element(svg) = &nodes[0] else { panic!() };
        assert_eq!(svg.attr("viewBox"), Some("0 0 2 2"));
        assert_eq!(svg.elements().count(), 1);
    }

    #[test]
    fn selects_by_class_and_descendant() {
        let nodes = parse(r#"<main><ul class="list"><li class="row"><b id="k">1</b></li></ul></main>"#);
        assert_eq!(select(&nodes, ".list .row").unwrap().tag, "li");
        assert_eq!(select(&nodes, "main b#k").unwrap().tag, "b");
        assert!(select(&nodes, "ul.nope").is_none());
    }
}
