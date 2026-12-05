//! MathML Core to the formula tree, and back.
//!
//! [`parse`] reads a `<math>` element or only what is inside one. It is a
//! small XML reader of its own: elements, attributes, text, entities
//! (numbers, XML names, and the names in `symbols.rs`), comments. Unknown
//! elements and wrong child counts become `merror` nodes in place, so one
//! mistake does not hide the rest of a formula. [`write()`] gives MathML for
//! the clipboard and for other programs.

use crate::symbols;
use crate::tex::ParseError;
use crate::tree::{Align, Form, Len, Node, Op, Style, Table, Variant, notation, parse_color};
use std::fmt::Write;

/// An element as read: name, attributes, children.
struct Element<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, String)>,
    children: Vec<Item<'a>>,
}

enum Item<'a> {
    Element(Element<'a>),
    Text(String),
}

struct Reader<'a> {
    src: &'a str,
    pos: usize,
    /// How many elements are open around `pos`.
    depth: usize,
}

/// How deep elements can be inside each other. The reader, the layout
/// and the writers call themselves once per level, so MathML from
/// outside must not choose the depth.
pub const MAX_DEPTH: usize = 100;

type Res<T> = Result<T, ParseError>;

impl<'a> Reader<'a> {
    fn fail<T>(&self, message: impl Into<String>) -> Res<T> {
        Err(ParseError { at: self.pos.min(self.src.len()), message: message.into() })
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn skip_space(&mut self) {
        self.pos = self.src.len() - self.rest().trim_start().len();
    }

    /// Text with its entities resolved.
    fn decode(&self, raw: &str) -> Res<String> {
        let mut out = String::with_capacity(raw.len());
        let mut rest = raw;
        while let Some(amp) = rest.find('&') {
            out.push_str(&rest[..amp]);
            rest = &rest[amp + 1..];
            let Some(end) = rest.find(';') else { return self.fail("'&' without ';' (write &amp; for a plain &)") };
            match symbols::entity(&rest[..end]) {
                Some(text) => out.push_str(&text),
                None => return self.fail(format!("unknown entity &{};", &rest[..end])),
            }
            rest = &rest[end + 1..];
        }
        out.push_str(rest);
        Ok(out)
    }

    /// A name: letters, digits, `-`, `_`, `:`.
    fn name(&mut self) -> &'a str {
        let rest = self.rest();
        let n = rest.find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | ':'))).unwrap_or(rest.len());
        self.pos += n;
        &rest[..n]
    }

    /// Items up to the end tag of `parent` (None: the end of the source).
    fn items(&mut self, parent: Option<&str>) -> Res<Vec<Item<'a>>> {
        let mut out = Vec::new();
        loop {
            let rest = self.rest();
            let lt = rest.find('<').unwrap_or(rest.len());
            if lt > 0 {
                let text = self.decode(&rest[..lt])?;
                // spaces are trimmed and runs of them are one space
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if !text.is_empty() {
                    out.push(Item::Text(text));
                }
                self.pos += lt;
            }
            let rest = self.rest();
            if rest.is_empty() {
                return match parent {
                    Some(p) => self.fail(format!("<{p}> is not closed")),
                    None => Ok(out),
                };
            }
            if let Some(comment) = rest.strip_prefix("<!--") {
                let Some(end) = comment.find("-->") else { return self.fail("a comment is not closed") };
                self.pos += 4 + end + 3;
            } else if rest.starts_with("</") {
                self.pos += 2;
                let name = self.name();
                self.skip_space();
                if !self.rest().starts_with('>') {
                    return self.fail("expected '>'");
                }
                self.pos += 1;
                return if parent == Some(name) { Ok(out) } else { self.fail(format!("</{name}> does not close {}", parent.map_or("anything".to_string(), |p| format!("<{p}>")))) };
            } else {
                out.push(Item::Element(self.element()?));
            }
        }
    }

    /// An element, from its `<`.
    fn element(&mut self) -> Res<Element<'a>> {
        self.pos += 1;
        let name = self.name();
        if name.is_empty() {
            return self.fail("expected an element name after '<'");
        }
        let mut attrs = Vec::new();
        loop {
            self.skip_space();
            let rest = self.rest();
            if rest.starts_with("/>") {
                self.pos += 2;
                return Ok(Element { name, attrs, children: Vec::new() });
            }
            if rest.starts_with('>') {
                if self.depth >= MAX_DEPTH {
                    return self.fail("the elements are nested too deep");
                }
                self.pos += 1;
                self.depth += 1;
                let children = self.items(Some(name))?;
                self.depth -= 1;
                return Ok(Element { name, attrs, children });
            }
            let attr = self.name();
            if attr.is_empty() {
                return self.fail(format!("<{name}> is not closed"));
            }
            self.skip_space();
            if !self.rest().starts_with('=') {
                attrs.push((attr, String::new()));
                continue;
            }
            self.pos += 1;
            self.skip_space();
            let rest = self.rest();
            let Some(quote) = rest.chars().next().filter(|q| matches!(q, '"' | '\'')) else { return self.fail("an attribute value needs quotes") };
            let Some(end) = rest[1..].find(quote) else { return self.fail("an attribute value is not closed") };
            attrs.push((attr, self.decode(&rest[1..1 + end])?));
            self.pos += end + 2;
        }
    }
}

impl Element<'_> {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.0 == name).map(|a| a.1.as_str())
    }

    fn flag(&self, name: &str) -> Option<bool> {
        self.attr(name).map(|v| v.trim() == "true")
    }

    fn len(&self, name: &str) -> Option<Len> {
        self.attr(name).and_then(Len::parse)
    }

    /// The text inside (of a token element).
    fn text(&self) -> String {
        let mut out = String::new();
        for c in &self.children {
            match c {
                Item::Text(t) => out.push_str(t),
                Item::Element(e) => out.push_str(&e.text()),
            }
        }
        out
    }

    /// The child elements as nodes.
    fn nodes(&self) -> Vec<Node> {
        self.children
            .iter()
            .filter_map(|c| match c {
                Item::Element(e) if e.name == "annotation" || e.name == "annotation-xml" => None,
                Item::Element(e) => Some(e.node()),
                // loose text in a container: shown as text
                Item::Text(t) => Some(Node::text(t.clone())),
            })
            .collect()
    }

    /// The children as one node (an inferred `mrow`).
    fn body(&self) -> Box<Node> {
        Box::new(Node::row(self.nodes()))
    }

    /// Exactly `N` children, else an error node.
    fn exactly<const N: usize>(&self) -> Result<[Box<Node>; N], Node> {
        let nodes = self.nodes();
        let found = nodes.len();
        <[Node; N]>::try_from(nodes).map(|a| a.map(Box::new)).map_err(|_| Node::error(format!("<{}> needs {N} children, found {found}", self.name)))
    }

    /// The style attributes any element can have.
    fn style(&self) -> Style {
        let level = self.attr("scriptlevel").and_then(|v| {
            let v = v.trim();
            Some((v.starts_with(['+', '-']), v.trim_start_matches('+').parse().ok()?))
        });
        Style { display: self.flag("displaystyle"), level, variant: self.attr("mathvariant").and_then(Variant::parse), color: self.attr("mathcolor").and_then(parse_color), size: self.len("mathsize") }
    }

    fn node(&self) -> Node {
        let mut style = self.style();
        let node = match self.name {
            "math" => {
                if self.attr("display") == Some("block") && style.display.is_none() {
                    style.display = Some(true);
                }
                *self.body()
            }
            "mrow" | "mstyle" | "semantics" | "mtd" | "none" => Node::Row(self.nodes()),
            "mi" => Node::Ident(self.text()),
            "mn" => Node::Number(self.text()),
            "mtext" | "ms" => Node::Text(self.text()),
            "mo" => Node::Op(Op {
                text: self.text(),
                form: self.attr("form").and_then(|f| [("prefix", Form::Prefix), ("infix", Form::Infix), ("postfix", Form::Postfix)].iter().find(|n| n.0 == f.trim()).map(|n| n.1)),
                lspace: self.len("lspace"),
                rspace: self.len("rspace"),
                stretchy: self.flag("stretchy"),
                symmetric: self.flag("symmetric"),
                largeop: self.flag("largeop"),
                movablelimits: self.flag("movablelimits"),
                minsize: self.len("minsize"),
                maxsize: self.len("maxsize"),
            }),
            "mspace" => Node::Space { width: self.len("width").unwrap_or_default(), height: self.len("height").unwrap_or_default(), depth: self.len("depth").unwrap_or_default() },
            "mfrac" => match self.exactly() {
                Ok([num, den]) => {
                    let thickness = self.attr("linethickness").and_then(|t| match t.trim() {
                        "thin" => Some(Len::em(0.02)),
                        "medium" => None,
                        "thick" => Some(Len::em(0.08)),
                        t => Len::parse(t),
                    });
                    Node::Frac { num, den, thickness }
                }
                Err(e) => e,
            },
            "msqrt" => Node::Sqrt(self.body()),
            "mroot" => self.exactly().map_or_else(|e| e, |[base, index]| Node::Root { base, index }),
            "msub" => self.exactly().map_or_else(|e| e, |[base, sub]| Node::Scripts { base, sub: Some(sub), sup: None }),
            "msup" => self.exactly().map_or_else(|e| e, |[base, sup]| Node::Scripts { base, sub: None, sup: Some(sup) }),
            "msubsup" => self.exactly().map_or_else(|e| e, |[base, sub, sup]| Node::Scripts { base, sub: Some(sub), sup: Some(sup) }),
            "munder" => self.exactly().map_or_else(|e| e, |[base, under]| Node::UnderOver { base, under: Some(under), over: None, accent: self.flag("accentunder") }),
            "mover" => self.exactly().map_or_else(|e| e, |[base, over]| Node::UnderOver { base, under: None, over: Some(over), accent: self.flag("accent") }),
            "munderover" => self.exactly().map_or_else(|e| e, |[base, under, over]| Node::UnderOver { base, under: Some(under), over: Some(over), accent: self.flag("accent") }),
            "mmultiscripts" => self.multiscripts(),
            "mtable" => {
                let list = |name: &str| self.attr(name).map(|v| v.split_whitespace().map(str::to_string).collect::<Vec<_>>()).unwrap_or_default();
                let rows = self.children.iter().filter_map(|c| match c {
                    Item::Element(row) if row.name == "mtr" => Some(row.nodes()),
                    Item::Element(cell) => Some(vec![cell.node()]),
                    Item::Text(_) => None,
                });
                Node::Table(Table {
                    rows: rows.collect(),
                    align: list("columnalign").iter().map(|a| [("left", Align::Left), ("right", Align::Right)].iter().find(|n| n.0 == a).map_or(Align::Center, |n| n.1)).collect(),
                    col_gap: list("columnspacing").iter().filter_map(|g| Len::parse(g)).collect(),
                    row_gap: self.len("rowspacing").unwrap_or_default(),
                    // the cells of a table are in inline style unless it says so
                    display: style.display.take().unwrap_or(false),
                })
            }
            "mpadded" => Node::Padded { body: self.body(), width: self.len("width"), height: self.len("height"), depth: self.len("depth"), lspace: self.len("lspace").unwrap_or_default(), voffset: self.len("voffset").unwrap_or_default() },
            "mphantom" => Node::Phantom(self.body()),
            "menclose" => {
                let bits = self.attr("notation").unwrap_or("box").split_whitespace().fold(0, |bits, n| bits | notation::NAMES.iter().find(|x| x.0 == n).map_or(0, |x| x.1));
                Node::Enclose(bits, self.body())
            }
            "merror" => Node::Error(self.body()),
            name => Node::error(format!("unknown element <{name}>")),
        };
        Node::styled(style, node)
    }

    fn multiscripts(&self) -> Node {
        let mut nodes = Vec::new();
        let mut split = None;
        for c in &self.children {
            if let Item::Element(e) = c {
                match e.name {
                    "mprescripts" => split = Some(nodes.len()),
                    "none" => nodes.push(None),
                    _ => nodes.push(Some(e.node())),
                }
            }
        }
        if nodes.is_empty() || nodes[0].is_none() {
            return Node::error("<mmultiscripts> needs a base");
        }
        let split = split.unwrap_or(nodes.len()).max(1);
        // an empty row is no script
        let pairs = |list: &[Option<Node>]| list.chunks(2).map(|p| (p[0].clone().filter(|n| *n != Node::Row(Vec::new())), p.get(1).cloned().flatten().filter(|n| *n != Node::Row(Vec::new())))).collect();
        Node::Multiscripts { base: Box::new(nodes[0].clone().unwrap()), post: pairs(&nodes[1..split]), pre: pairs(&nodes[split..]) }
    }
}

/// Parse MathML: a `<math>` element, or the elements inside one.
/// `display="block"` on `<math>` gives a tree in display style.
pub fn parse(src: &str) -> Result<Node, ParseError> {
    let mut reader = Reader { src, pos: 0, depth: 0 };
    let top = Element { name: "mrow", attrs: Vec::new(), children: reader.items(None)? };
    Ok(Node::row(top.nodes()))
}

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

fn token(out: &mut String, name: &str, attrs: &str, text: &str) {
    let _ = write!(out, "<{name}{attrs}>");
    escape(text, out);
    let _ = write!(out, "</{name}>");
}

/// `<name attrs>children</name>`; an absent child is an empty `mrow`.
fn element(out: &mut String, name: &str, attrs: &str, children: &[Option<&Node>]) {
    let _ = write!(out, "<{name}{attrs}>");
    for c in children {
        match c {
            Some(n) => write_node(n, out),
            None => out.push_str("<mrow></mrow>"),
        }
    }
    let _ = write!(out, "</{name}>");
}

/// The children of an inferred `mrow`.
fn inner(node: &Node) -> Vec<Option<&Node>> {
    match node {
        Node::Row(list) => list.iter().map(Some).collect(),
        n => vec![Some(n)],
    }
}

fn write_node(node: &Node, out: &mut String) {
    fn b(n: &Option<Box<Node>>) -> Option<&Node> {
        n.as_deref()
    }
    match node {
        Node::Row(list) => element(out, "mrow", "", &list.iter().map(Some).collect::<Vec<_>>()),
        Node::Ident(t) => token(out, "mi", "", t),
        Node::Number(t) => token(out, "mn", "", t),
        Node::Text(t) => token(out, "mtext", "", t),
        Node::Op(op) => {
            let mut a = String::new();
            if let Some(f) = op.form {
                let _ = write!(a, " form=\"{}\"", ["prefix", "infix", "postfix"][f as usize]);
            }
            for (name, v) in [("lspace", op.lspace), ("rspace", op.rspace), ("minsize", op.minsize), ("maxsize", op.maxsize)] {
                if let Some(v) = v {
                    let _ = write!(a, " {name}=\"{}\"", v.write());
                }
            }
            for (name, v) in [("stretchy", op.stretchy), ("symmetric", op.symmetric), ("largeop", op.largeop), ("movablelimits", op.movablelimits)] {
                if let Some(v) = v {
                    let _ = write!(a, " {name}=\"{v}\"");
                }
            }
            token(out, "mo", &a, &op.text);
        }
        Node::Space { width, height, depth } => {
            let _ = write!(out, "<mspace width=\"{}\"", width.write());
            for (name, v) in [("height", height), ("depth", depth)] {
                if *v != Len::default() {
                    let _ = write!(out, " {name}=\"{}\"", v.write());
                }
            }
            out.push_str("/>");
        }
        Node::Frac { num, den, thickness } => element(out, "mfrac", &thickness.map(|t| format!(" linethickness=\"{}\"", t.write())).unwrap_or_default(), &[Some(num), Some(den)]),
        Node::Sqrt(body) => element(out, "msqrt", "", &inner(body)),
        Node::Root { base, index } => element(out, "mroot", "", &[Some(base), Some(index)]),
        Node::Scripts { base, sub, sup } => match (b(sub), b(sup)) {
            (Some(sub), None) => element(out, "msub", "", &[Some(base), Some(sub)]),
            (None, Some(sup)) => element(out, "msup", "", &[Some(base), Some(sup)]),
            (sub, sup) => element(out, "msubsup", "", &[Some(base), sub, sup]),
        },
        Node::UnderOver { base, under, over, accent } => {
            let attr = |name: &str| accent.map(|a| format!(" {name}=\"{a}\"")).unwrap_or_default();
            match (b(under), b(over)) {
                (Some(under), None) => element(out, "munder", &attr("accentunder"), &[Some(base), Some(under)]),
                (None, Some(over)) => element(out, "mover", &attr("accent"), &[Some(base), Some(over)]),
                (under, over) => element(out, "munderover", &attr("accent"), &[Some(base), under, over]),
            }
        }
        Node::Multiscripts { base, post, pre } => {
            out.push_str("<mmultiscripts>");
            write_node(base, out);
            let pairs = |list: &[(Option<Node>, Option<Node>)], out: &mut String| {
                for (sub, sup) in list {
                    for s in [sub, sup] {
                        match s {
                            Some(n) => write_node(n, out),
                            None => out.push_str("<mrow></mrow>"),
                        }
                    }
                }
            };
            pairs(post, out);
            if !pre.is_empty() {
                out.push_str("<mprescripts/>");
                pairs(pre, out);
            }
            out.push_str("</mmultiscripts>");
        }
        Node::Table(t) => {
            let mut a = String::new();
            if !t.align.is_empty() {
                let names: Vec<&str> = t.align.iter().map(|x| ["left", "center", "right"][*x as usize]).collect();
                let _ = write!(a, " columnalign=\"{}\"", names.join(" "));
            }
            if !t.col_gap.is_empty() {
                let gaps: Vec<String> = t.col_gap.iter().map(|g| g.write()).collect();
                let _ = write!(a, " columnspacing=\"{}\"", gaps.join(" "));
            }
            if t.row_gap != Len::default() {
                let _ = write!(a, " rowspacing=\"{}\"", t.row_gap.write());
            }
            if t.display {
                a.push_str(" displaystyle=\"true\"");
            }
            let _ = write!(out, "<mtable{a}>");
            for row in &t.rows {
                out.push_str("<mtr>");
                for cell in row {
                    element(out, "mtd", "", &inner(cell));
                }
                out.push_str("</mtr>");
            }
            out.push_str("</mtable>");
        }
        Node::Padded { body, width, height, depth, lspace, voffset } => {
            let mut a = String::new();
            for (name, v) in [("width", *width), ("height", *height), ("depth", *depth), ("lspace", Some(*lspace).filter(|l| *l != Len::default())), ("voffset", Some(*voffset).filter(|l| *l != Len::default()))] {
                if let Some(v) = v {
                    let _ = write!(a, " {name}=\"{}\"", v.write());
                }
            }
            element(out, "mpadded", &a, &inner(body));
        }
        Node::Phantom(body) => element(out, "mphantom", "", &inner(body)),
        Node::Style(s, body) => {
            let mut a = String::new();
            if let Some(d) = s.display {
                let _ = write!(a, " displaystyle=\"{d}\"");
            }
            if let Some((relative, v)) = s.level {
                let _ = write!(a, " scriptlevel=\"{}{v}\"", if relative && v >= 0 { "+" } else { "" });
            }
            if let Some(v) = s.variant {
                let _ = write!(a, " mathvariant=\"{}\"", v.name());
            }
            if let Some(c) = s.color {
                let _ = write!(a, " mathcolor=\"#{:06x}\"", c & 0xFF_FFFF);
            }
            if let Some(size) = s.size {
                let _ = write!(a, " mathsize=\"{}\"", size.write());
            }
            element(out, "mstyle", &a, &inner(body));
        }
        Node::Enclose(bits, body) => {
            let names: Vec<&str> = notation::NAMES.iter().filter(|n| bits & n.1 != 0).map(|n| n.0).collect();
            element(out, "menclose", &format!(" notation=\"{}\"", names.join(" ")), &inner(body));
        }
        Node::Error(body) => element(out, "merror", "", &inner(body)),
    }
}

/// The tree as a MathML `<math>` element (`display`: `display="block"`).
pub fn write(node: &Node, display: bool) -> String {
    let mut out = String::from("<math xmlns=\"http://www.w3.org/1998/Math/MathML\"");
    if display {
        out.push_str(" display=\"block\"");
    }
    out.push('>');
    for n in inner(node).into_iter().flatten() {
        write_node(n, &mut out);
    }
    out.push_str("</math>");
    out
}
