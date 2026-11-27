//! Minimal XML parser producing an element tree (text nodes are dropped).

use crate::Error;

pub(crate) struct Element {
    /// Local name (namespace prefix stripped).
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    /// Byte offset of the `<`.
    pub pos: usize,
    /// The text of a text node (name `#text`). Text is kept only inside
    /// `style`, `text`, `tspan` and `textPath`.
    pub text: String,
    /// Declarations from `<style>` sheets that match this element, in
    /// cascade order, and the `!important` ones (css.rs).
    pub css: Vec<(String, String)>,
    pub css_important: Vec<(String, String)>,
}

impl Element {
    pub fn new(name: String, pos: usize) -> Element {
        Element { name, attrs: Vec::new(), children: Vec::new(), pos, text: String::new(), css: Vec::new(), css_important: Vec::new() }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// All the text inside, in document order.
    pub fn text_content(&self) -> String {
        let mut out = String::new();
        fn add(e: &Element, out: &mut String) {
            out.push_str(&e.text);
            for c in &e.children {
                add(c, out);
            }
        }
        add(self, &mut out);
        out
    }
}

/// Elements whose text is kept.
fn keeps_text(name: &str) -> bool {
    matches!(local_str(name), "style" | "text" | "tspan" | "textPath")
}

fn local_str(n: &str) -> &str {
    n.rsplit(':').next().unwrap_or(n)
}

/// Add a text node to the element on top of the stack, if it keeps text.
fn add_text(stack: &mut [Element], text: String, pos: usize) {
    if let Some(top) = stack.last_mut()
        && keeps_text(&top.name)
        && !text.is_empty()
    {
        let mut t = Element::new("#text".into(), pos);
        t.text = text;
        top.children.push(t);
    }
}

const MAX_DEPTH: usize = 256;

fn local(n: &str) -> String {
    n.rsplit(':').next().unwrap_or(n).to_string()
}

/// Decode the predefined and numeric entities. Unknown entities stay verbatim.
pub(crate) fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let semi = rest.find(';').filter(|&j| j <= 12);
        let rep = semi.and_then(|j| {
            let ent = &rest[1..j];
            let c = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    let num = ent.strip_prefix('#')?;
                    let v = match num.strip_prefix(['x', 'X']) {
                        Some(h) => u32::from_str_radix(h, 16).ok()?,
                        None => num.parse::<u32>().ok()?,
                    };
                    char::from_u32(v)
                }
            };
            c.map(|c| (c, j))
        });
        match rep {
            Some((c, j)) => {
                out.push(c);
                rest = &rest[j + 1..];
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

struct P<'a> {
    src: &'a str,
    b: &'a [u8],
    p: usize,
}

impl P<'_> {
    fn err(&self, pos: usize, msg: impl Into<String>) -> Error {
        crate::error_at(self.src, pos, msg)
    }
    fn starts(&self, s: &str) -> bool {
        self.b[self.p..].starts_with(s.as_bytes())
    }
    fn find(&self, s: &str, from: usize) -> Option<usize> {
        self.src.get(from..)?.find(s).map(|i| i + from)
    }
    fn skip_ws(&mut self) {
        while self.p < self.b.len() && self.b[self.p].is_ascii_whitespace() {
            self.p += 1;
        }
    }
}

fn finish(stack: &mut [Element], root: &mut Option<Element>, mut e: Element) {
    e.name = local(&e.name);
    match stack.last_mut() {
        Some(par) => par.children.push(e),
        None => *root = Some(e),
    }
}

pub(crate) fn parse(src: &str) -> Result<Element, Error> {
    let mut ps = P { src, b: src.as_bytes(), p: if src.starts_with('\u{feff}') { 3 } else { 0 } };
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    while ps.p < ps.b.len() {
        if ps.b[ps.p] != b'<' {
            let end = ps.find("<", ps.p).unwrap_or(ps.b.len());
            if stack.is_empty() && ps.b[ps.p..end].iter().any(|c| !c.is_ascii_whitespace()) {
                return Err(ps.err(ps.p, "text outside of the root element"));
            }
            add_text(&mut stack, decode(&src[ps.p..end]), ps.p);
            ps.p = end;
            continue;
        }
        if ps.starts("<!--") {
            let e = ps.find("-->", ps.p + 4).ok_or_else(|| ps.err(ps.p, "unterminated comment"))?;
            ps.p = e + 3;
        } else if ps.starts("<![CDATA[") {
            let e = ps.find("]]>", ps.p + 9).ok_or_else(|| ps.err(ps.p, "unterminated CDATA section"))?;
            add_text(&mut stack, src[ps.p + 9..e].to_string(), ps.p);
            ps.p = e + 3;
        } else if ps.starts("<?") {
            let e = ps.find("?>", ps.p + 2).ok_or_else(|| ps.err(ps.p, "unterminated processing instruction"))?;
            ps.p = e + 2;
        } else if ps.starts("<!") {
            let start = ps.p;
            let mut depth = 0i32;
            let mut q = ps.p + 2;
            loop {
                match ps.b.get(q) {
                    None => return Err(ps.err(start, "unterminated declaration")),
                    Some(b'[') => depth += 1,
                    Some(b']') => depth -= 1,
                    Some(b'>') if depth <= 0 => break,
                    _ => {}
                }
                q += 1;
            }
            ps.p = q + 1;
        } else if ps.starts("</") {
            let start = ps.p;
            let e = ps.find(">", ps.p).ok_or_else(|| ps.err(start, "unterminated closing tag"))?;
            let name = src[ps.p + 2..e].trim();
            let top = stack.pop().ok_or_else(|| ps.err(start, format!("unexpected closing tag </{name}>")))?;
            if top.name != name {
                return Err(ps.err(start, format!("mismatched closing tag: expected </{}>, found </{name}>", top.name)));
            }
            ps.p = e + 1;
            finish(&mut stack, &mut root, top);
        } else {
            let start = ps.p;
            if stack.is_empty() && root.is_some() {
                return Err(ps.err(start, "multiple root elements"));
            }
            if stack.len() >= MAX_DEPTH {
                return Err(ps.err(start, "elements nested too deeply"));
            }
            ps.p += 1;
            let ns = ps.p;
            while ps.p < ps.b.len() && !matches!(ps.b[ps.p], b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>') {
                ps.p += 1;
            }
            if ps.p == ns {
                return Err(ps.err(start, "expected element name after '<'"));
            }
            let mut el = Element::new(src[ns..ps.p].to_string(), start);
            loop {
                ps.skip_ws();
                let Some(&c) = ps.b.get(ps.p) else {
                    return Err(ps.err(ps.p, format!("unexpected end of input inside <{}>", el.name)));
                };
                if c == b'>' {
                    ps.p += 1;
                    stack.push(el);
                    break;
                }
                if c == b'/' {
                    if ps.b.get(ps.p + 1) != Some(&b'>') {
                        return Err(ps.err(ps.p, "expected '>' after '/'"));
                    }
                    ps.p += 2;
                    finish(&mut stack, &mut root, el);
                    break;
                }
                let an = ps.p;
                while ps.p < ps.b.len() && !matches!(ps.b[ps.p], b' ' | b'\t' | b'\n' | b'\r' | b'=' | b'/' | b'>') {
                    ps.p += 1;
                }
                if ps.p == an {
                    return Err(ps.err(an, "unexpected character in tag"));
                }
                let aname = src[an..ps.p].to_string();
                ps.skip_ws();
                if ps.b.get(ps.p) != Some(&b'=') {
                    return Err(ps.err(ps.p, format!("expected '=' after attribute '{aname}'")));
                }
                ps.p += 1;
                ps.skip_ws();
                let q = match ps.b.get(ps.p) {
                    Some(&q @ (b'"' | b'\'')) => q,
                    _ => return Err(ps.err(ps.p, "expected quoted attribute value")),
                };
                let vs = ps.p + 1;
                let ve = ps.b[vs..]
                    .iter()
                    .position(|&c| c == q)
                    .map(|i| i + vs)
                    .ok_or_else(|| ps.err(ps.p, "unterminated attribute value"))?;
                el.attrs.push((aname, decode(&src[vs..ve])));
                ps.p = ve + 1;
            }
        }
    }
    if let Some(open) = stack.last() {
        return Err(ps.err(open.pos, format!("unclosed element <{}>", open.name)));
    }
    root.ok_or_else(|| ps.err(src.len(), "no root element"))
}
