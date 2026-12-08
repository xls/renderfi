//! Reads the JSX of a React source file (`.jsx`, `.tsx`) well enough to
//! find what a captured DOM cannot show: which text is a value, which
//! elements are rows of a list, which are shown on a condition, and the
//! handlers. It is not a JavaScript parser. It walks the code, skips
//! strings, template literals, comments and regular expressions, and reads
//! each JSX element it meets, with its attributes and children.

use std::collections::HashMap;

/// A node of JSX.
#[derive(Clone, Debug)]
pub enum JNode {
    Elem(JElem),
    /// `<>...</>`
    Fragment(Vec<JNode>),
    /// Text as written, entities decoded.
    Text(String),
    Expr(JExpr),
}

#[derive(Clone, Debug)]
pub struct JElem {
    pub tag: String,
    pub attrs: Vec<(String, JAttr)>,
    pub children: Vec<JNode>,
    /// 1-based line in the source.
    pub line: usize,
}

impl JElem {
    pub fn attr(&self, name: &str) -> Option<&JAttr> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, a)| a)
    }

    /// An element of HTML (a lower-case name), not a component.
    pub fn is_html(&self) -> bool {
        self.tag.starts_with(|c: char| c.is_ascii_lowercase())
    }
}

#[derive(Clone, Debug)]
pub enum JAttr {
    Str(String),
    Expr(String),
    /// A name with no value: `disabled`.
    Bool,
    /// `{...props}`
    Spread(String),
}

/// What a `{...}` child of JSX is.
#[derive(Clone, Debug)]
pub enum JExpr {
    /// A value with no JSX in it: text, or a node that a prop carries.
    Plain(String),
    /// `list.map((item, i) => <row/>)`
    Map { list: String, item: Option<String>, fields: Vec<String>, index: Option<String>, body: Box<JNode> },
    /// `when && <a/>` or `when ? <a/> : <b/>`
    Cond { when: String, then: Box<JNode>, otherwise: Option<Box<JNode>> },
    /// Code with JSX in it that is none of the above.
    Other { code: String, parts: Vec<JNode> },
}

/// A JSX tree that is not inside another one, and the function it is in.
#[derive(Clone, Debug)]
pub struct JRoot {
    pub node: JNode,
    /// The function (or `const`) the JSX is in.
    pub owner: Option<String>,
    /// `const name = <jsx>`: the name.
    pub var: Option<String>,
    pub line: usize,
}

/// A function of the file: a component when its name starts with a capital.
#[derive(Clone, Debug)]
pub struct Func {
    pub name: String,
    /// The names of the props: the destructured names, or the one name of
    /// the props object.
    pub params: Vec<String>,
    /// `true`: the params were destructured (`{ a, b }`).
    pub destructured: bool,
    pub start: usize,
    pub end: usize,
}

/// A source file, read.
#[derive(Clone, Debug, Default)]
pub struct Source {
    pub path: String,
    pub roots: Vec<JRoot>,
    pub funcs: Vec<Func>,
    /// `const name = value` (any value), by name: where each is in the
    /// file and the text of its value.
    pub consts: HashMap<String, Vec<(usize, String)>>,
}

impl Source {
    pub fn read(path: &str, text: &str) -> Source {
        let mut s = Scanner { src: text, base: 0 };
        let mut found = Vec::new();
        s.code_until(0, None, &mut found);
        let funcs = s.functions();
        let consts = s.consts();
        let mut roots = Vec::new();
        for (start, _end, node) in found {
            let owner = funcs.iter().filter(|f| f.start <= start && start < f.end).min_by_key(|f| f.end - f.start).map(|f| f.name.clone());
            let var = s.assigned_name(start);
            roots.push(JRoot { node, owner, var, line: line_of(text, start) });
        }
        Source { path: path.to_string(), roots, funcs, consts }
    }

    /// The JSX trees that a component returns (every `return` of it).
    pub fn component_roots(&self, name: &str) -> Vec<&JRoot> {
        self.roots.iter().filter(|r| r.owner.as_deref() == Some(name) && r.var.is_none()).collect()
    }

    pub fn func(&self, name: &str) -> Option<&Func> {
        self.funcs.iter().find(|f| f.name == name)
    }
}

fn line_of(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].bytes().filter(|&b| b == b'\n').count() + 1
}

const KEYWORDS_BEFORE_VALUE: [&str; 8] = ["return", "yield", "default", "case", "await", "in", "of", "typeof"];

/// The kind of the token before a position: can a value (JSX, a regular
/// expression) start here?
#[derive(Clone, Copy, PartialEq)]
enum Prev {
    Start,
    /// An operator or an open bracket: a value can start.
    Op,
    /// A value ended (a name, a number, `)` or `]`): `<` compares.
    Value,
}

struct Scanner<'a> {
    src: &'a str,
    /// The lines of the file before `src` (it can be a piece of the file).
    base: usize,
}

impl Scanner<'_> {
    fn b(&self, i: usize) -> u8 {
        self.src.as_bytes().get(i).copied().unwrap_or(0)
    }

    /// Walks code from `i` to the first `stop` (or closing bracket) that is
    /// not inside brackets, and returns its index. JSX trees met on the way
    /// are read and added to `found` as (start, end, node).
    fn code_until(&mut self, mut i: usize, stop: Option<u8>, found: &mut Vec<(usize, usize, JNode)>) -> usize {
        let bytes = self.src.as_bytes();
        let mut depth: Vec<u8> = Vec::new();
        let mut prev = Prev::Start;
        while i < bytes.len() {
            let c = bytes[i];
            if depth.is_empty() && Some(c) == stop {
                return i;
            }
            match c {
                b'"' | b'\'' => {
                    i = self.skip_string(i);
                    prev = Prev::Value;
                    continue;
                }
                b'`' => {
                    i = self.skip_template(i);
                    prev = Prev::Value;
                    continue;
                }
                b'/' if self.b(i + 1) == b'/' => {
                    i = self.src[i..].find('\n').map(|e| i + e).unwrap_or(bytes.len());
                    continue;
                }
                b'/' if self.b(i + 1) == b'*' => {
                    i = self.src[i + 2..].find("*/").map(|e| i + 2 + e + 2).unwrap_or(bytes.len());
                    continue;
                }
                b'/' if prev != Prev::Value => {
                    i = self.skip_regex(i);
                    prev = Prev::Value;
                    continue;
                }
                b'<' if prev != Prev::Value && (self.b(i + 1).is_ascii_alphabetic() || self.b(i + 1) == b'>') => {
                    if let Some((node, end)) = self.element(i) {
                        found.push((i, end, node));
                        i = end;
                        prev = Prev::Value;
                        continue;
                    }
                    prev = Prev::Op;
                    i += 1;
                    continue;
                }
                b'(' | b'[' | b'{' => {
                    depth.push(c);
                    prev = Prev::Op;
                }
                b')' | b']' | b'}' => {
                    if depth.pop().is_none() {
                        return i;
                    }
                    prev = if c == b'}' { Prev::Op } else { Prev::Value };
                }
                c if c.is_ascii_alphanumeric() || c == b'_' || c == b'$' => {
                    let start = i;
                    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$') {
                        i += 1;
                    }
                    let word = &self.src[start..i];
                    prev = if KEYWORDS_BEFORE_VALUE.contains(&word) { Prev::Op } else { Prev::Value };
                    continue;
                }
                c if c.is_ascii_whitespace() => {}
                c if c >= 0x80 => prev = Prev::Value,
                _ => prev = Prev::Op,
            }
            i += 1;
        }
        bytes.len()
    }

    fn skip_string(&self, i: usize) -> usize {
        let q = self.b(i);
        let bytes = self.src.as_bytes();
        let mut j = i + 1;
        while j < bytes.len() {
            match bytes[j] {
                b'\\' => j += 2,
                c if c == q => return j + 1,
                b'\n' => return j,
                _ => j += 1,
            }
        }
        bytes.len()
    }

    fn skip_template(&mut self, i: usize) -> usize {
        let bytes = self.src.as_bytes();
        let mut j = i + 1;
        while j < bytes.len() {
            match bytes[j] {
                b'\\' => j += 2,
                b'`' => return j + 1,
                b'$' if self.b(j + 1) == b'{' => {
                    let mut inner = Vec::new();
                    let end = self.code_until(j + 2, Some(b'}'), &mut inner);
                    j = end + 1;
                }
                _ => j += 1,
            }
        }
        bytes.len()
    }

    fn skip_regex(&self, i: usize) -> usize {
        let bytes = self.src.as_bytes();
        let mut j = i + 1;
        let mut class = false;
        while j < bytes.len() {
            match bytes[j] {
                b'\\' => j += 2,
                b'[' => {
                    class = true;
                    j += 1
                }
                b']' => {
                    class = false;
                    j += 1
                }
                b'/' if !class => {
                    j += 1;
                    while j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                        j += 1;
                    }
                    return j;
                }
                b'\n' => return i + 1,
                _ => j += 1,
            }
        }
        i + 1
    }

    fn skip_space(&self, mut i: usize) -> usize {
        let bytes = self.src.as_bytes();
        loop {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if self.src[i..].starts_with("/*") {
                i = self.src[i + 2..].find("*/").map(|e| i + 2 + e + 2).unwrap_or(bytes.len());
            } else if self.src[i..].starts_with("//") {
                i = self.src[i..].find('\n').map(|e| i + e).unwrap_or(bytes.len());
            } else {
                return i;
            }
        }
    }

    /// Reads a JSX element or fragment at `i` (a `<`). `None` when it is
    /// not JSX after all (a type argument, a comparison).
    fn element(&mut self, i: usize) -> Option<(JNode, usize)> {
        let line = line_of(self.src, i) + self.base;
        let bytes = self.src.as_bytes();
        let mut j = i + 1;
        if self.b(j) == b'>' {
            let (children, end) = self.children(j + 1, "")?;
            return Some((JNode::Fragment(children), end));
        }
        let name_start = j;
        while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'_' | b'$' | b'.' | b':' | b'-')) {
            j += 1;
        }
        let tag = self.src[name_start..j].to_string();
        let mut attrs = Vec::new();
        loop {
            j = self.skip_space(j);
            match self.b(j) {
                0 => return None,
                b'/' if self.b(j + 1) == b'>' => {
                    return Some((JNode::Elem(JElem { tag, attrs, children: Vec::new(), line }), j + 2));
                }
                b'>' => {
                    let (children, end) = self.children(j + 1, &tag)?;
                    return Some((JNode::Elem(JElem { tag, attrs, children, line }), end));
                }
                b'{' => {
                    let mut inner = Vec::new();
                    let end = self.code_until(j + 1, Some(b'}'), &mut inner);
                    let code = self.src[j + 1..end].trim();
                    attrs.push((String::new(), JAttr::Spread(code.trim_start_matches("...").to_string())));
                    j = end + 1;
                }
                c if c.is_ascii_alphabetic() || c == b'_' => {
                    let start = j;
                    while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'_' | b'-' | b':')) {
                        j += 1;
                    }
                    let name = self.src[start..j].to_string();
                    let k = self.skip_space(j);
                    if self.b(k) != b'=' {
                        attrs.push((name, JAttr::Bool));
                        continue;
                    }
                    let v = self.skip_space(k + 1);
                    match self.b(v) {
                        q @ (b'"' | b'\'') => {
                            let end = self.src[v + 1..].find(q as char).map(|e| v + 1 + e)?;
                            attrs.push((name, JAttr::Str(crate::html::decode(&self.src[v + 1..end]))));
                            j = end + 1;
                        }
                        b'{' => {
                            let mut inner = Vec::new();
                            let end = self.code_until(v + 1, Some(b'}'), &mut inner);
                            attrs.push((name, JAttr::Expr(self.src[v + 1..end].trim().to_string())));
                            j = end + 1;
                        }
                        b'<' => {
                            let (_, end) = self.element(v)?;
                            attrs.push((name, JAttr::Expr(self.src[v..end].to_string())));
                            j = end;
                        }
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
    }

    /// The children of an element up to its end tag; returns them and the
    /// index after the end tag.
    fn children(&mut self, mut j: usize, tag: &str) -> Option<(Vec<JNode>, usize)> {
        let bytes = self.src.as_bytes();
        let mut out = Vec::new();
        while j < bytes.len() {
            if self.src[j..].starts_with("</") {
                let end = self.src[j..].find('>').map(|e| j + e)?;
                let name = self.src[j + 2..end].trim();
                if name != tag {
                    return None;
                }
                return Some((out, end + 1));
            }
            match bytes[j] {
                b'<' => {
                    let (node, end) = self.element(j)?;
                    out.push(node);
                    j = end;
                }
                b'{' => {
                    let mut inner = Vec::new();
                    let end = self.code_until(j + 1, Some(b'}'), &mut inner);
                    let code = &self.src[j + 1..end];
                    if let Some(e) = classify_at(code, self.base + line_of(self.src, j + 1) - 1) {
                        out.push(JNode::Expr(e));
                    }
                    j = end + 1;
                }
                _ => {
                    let end = self.src[j..].find(['<', '{']).map(|e| j + e).unwrap_or(bytes.len());
                    let text = jsx_text(&self.src[j..end]);
                    if !text.is_empty() {
                        out.push(JNode::Text(text));
                    }
                    j = end;
                }
            }
        }
        None
    }

    /// The functions of the file: `function Name(...)`, and
    /// `const Name = (...) =>` / `const Name = function` / `memo(...)`.
    fn functions(&mut self) -> Vec<Func> {
        let mut out = Vec::new();
        let src = self.src;
        let mut at = 0;
        while let Some(off) = next_word(src, at, "function") {
            let mut j = self.skip_space(off + 8);
            if self.b(j) == b'*' {
                j = self.skip_space(j + 1);
            }
            let name_start = j;
            while self.b(j).is_ascii_alphanumeric() || self.b(j) == b'_' || self.b(j) == b'$' {
                j += 1;
            }
            let mut name = src[name_start..j].to_string();
            if name.is_empty() {
                // `const Name = memo(function (...) {` or `= function (`
                name = self.assigned_name(off).unwrap_or_default();
            }
            at = off + 8;
            let j = self.skip_space(j);
            if self.b(j) != b'(' || name.is_empty() {
                continue;
            }
            let (params, destructured, after) = self.params(j);
            // the body: the first `{` after the params (past a return type)
            let Some(open) = src[after..].find('{').map(|e| after + e) else { continue };
            let mut inner = Vec::new();
            let close = self.code_until(open + 1, None, &mut inner);
            out.push(Func { name, params, destructured, start: off, end: close + 1 });
        }
        // arrow functions assigned to a name
        let mut at = 0;
        while let Some(off) = src[at..].find("=>").map(|e| at + e) {
            at = off + 2;
            // the params end right before the arrow (past a return type)
            let before = src[..off].trim_end();
            let Some(name_at) = self.arrow_owner(before) else { continue };
            let (name, params_at) = name_at;
            let (params, destructured, _) = if src.as_bytes().get(params_at) == Some(&b'(') {
                self.params(params_at)
            } else {
                let end = src[params_at..].find(|c: char| !(c.is_alphanumeric() || c == '_')).map(|e| params_at + e).unwrap_or(params_at);
                (vec![src[params_at..end].to_string()], false, end)
            };
            let body = self.skip_space(off + 2);
            let end = if self.b(body) == b'{' || self.b(body) == b'(' {
                let mut inner = Vec::new();
                self.code_until(body + 1, None, &mut inner) + 1
            } else {
                let mut inner = Vec::new();
                self.code_until(body, Some(b';'), &mut inner)
            };
            out.push(Func { name, params, destructured, start: params_at, end });
        }
        out
    }

    /// For the text before an `=>`: the name the arrow function is given
    /// (`const Name = (`, `const Name = memo((`) and where its params start.
    fn arrow_owner(&self, before: &str) -> Option<(String, usize)> {
        let src = self.src;
        let params_at = if before.ends_with(')') || before.contains("):") {
            // find the `(` that opens the params: walk back over balanced brackets
            let bytes = before.as_bytes();
            let mut i = bytes.len();
            // skip a return type `): Type`
            if !before.ends_with(')') {
                i = before.rfind("):")? + 1;
            }
            let mut depth = 0i32;
            loop {
                if i == 0 {
                    return None;
                }
                i -= 1;
                match bytes[i] {
                    b')' | b']' | b'}' => depth += 1,
                    b'(' | b'[' | b'{' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            i
        } else {
            before.rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).map(|e| e + 1).unwrap_or(0)
        };
        // what comes before the params: `= `, `= memo(`, `= forwardRef(`, `async `
        let head = src[..params_at].trim_end();
        let head = head.strip_suffix("async").map(str::trim_end).unwrap_or(head);
        let head = head.strip_suffix('(').map(|h| {
            let h = h.trim_end();
            let w = h.rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')).map(|e| e + 1).unwrap_or(0);
            h[..w].trim_end()
        });
        let head = head.unwrap_or(src[..params_at].trim_end());
        let head = head.strip_suffix('=')?.trim_end();
        // `const Name: Type =`
        let head = match head.rfind(':') {
            Some(c) if !head[c..].contains('(') => head[..c].trim_end(),
            _ => head,
        };
        let start = head.rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).map(|e| e + 1).unwrap_or(0);
        let name = &head[start..];
        let decl = head[..start].trim_end();
        if name.is_empty() || !(decl.ends_with("const") || decl.ends_with("let") || decl.ends_with("var")) {
            return None;
        }
        Some((name.to_string(), params_at))
    }

    /// The params at `(`: names, whether they were destructured, the index after `)`.
    fn params(&mut self, open: usize) -> (Vec<String>, bool, usize) {
        let mut inner = Vec::new();
        let close = self.code_until(open + 1, None, &mut inner);
        let text = self.src[open + 1..close].trim();
        let mut names = Vec::new();
        let destructured = text.starts_with('{');
        if destructured {
            let mut s2 = Scanner { src: text, base: 0 };
            let end = s2.code_until(1, None, &mut Vec::new());
            for part in split_top(&text[1..end], b',') {
                let part = part.trim().trim_start_matches("...");
                let name: String = part.chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$').collect();
                if !name.is_empty() {
                    names.push(name);
                }
            }
        } else if let Some(first) = split_top(text, b',').first() {
            let name: String = first.trim().chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$').collect();
            if !name.is_empty() {
                names.push(name);
            }
        }
        (names, destructured, close + 1)
    }

    /// `const name = ...`: every such value, by name.
    fn consts(&mut self) -> HashMap<String, Vec<(usize, String)>> {
        let mut out: HashMap<String, Vec<(usize, String)>> = HashMap::new();
        let src = self.src;
        for kw in ["const", "let"] {
            let mut at = 0;
            while let Some(off) = next_word(src, at, kw) {
                at = off + kw.len();
                let j = self.skip_space(at);
                let mut k = j;
                while self.b(k).is_ascii_alphanumeric() || self.b(k) == b'_' || self.b(k) == b'$' {
                    k += 1;
                }
                if k == j {
                    continue;
                }
                let name = src[j..k].to_string();
                // past a type: up to the `=`
                let Some(eq) = src[k..].find(['=', ';', '\n']).map(|e| k + e) else { continue };
                if self.b(eq) != b'=' || self.b(eq + 1) == b'=' || self.b(eq + 1) == b'>' {
                    continue;
                }
                let mut inner = Vec::new();
                let end = self.code_until(eq + 1, Some(b';'), &mut inner);
                out.entry(name).or_default().push((off, src[eq + 1..end].trim().to_string()));
            }
        }
        out
    }

    /// `const name = <jsx>` (or `= (<jsx>)`): the name.
    fn assigned_name(&self, at: usize) -> Option<String> {
        let before = self.src[..at].trim_end();
        let before = before.strip_suffix('(').map(str::trim_end).unwrap_or(before);
        let before = before.strip_suffix('=')?.trim_end();
        if before.ends_with(['=', '!', '<', '>']) {
            return None;
        }
        let start = before.rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).map(|e| e + 1).unwrap_or(0);
        let decl = before[..start].trim_end();
        (decl.ends_with("const") || decl.ends_with("let")).then(|| before[start..].to_string())
    }
}

/// The next `word` (as a whole word) at or after `at`.
fn next_word(src: &str, mut at: usize, word: &str) -> Option<usize> {
    while let Some(off) = src[at..].find(word).map(|e| at + e) {
        let before = src[..off].chars().next_back();
        let after = src[off + word.len()..].chars().next();
        let edge = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '$'));
        if edge(before) && edge(after) {
            return Some(off);
        }
        at = off + word.len();
    }
    None
}

/// JSX text: lines are trimmed, lines with only white space go, and the
/// lines left are joined with a space (React's rule).
pub fn jsx_text(raw: &str) -> String {
    let text = crate::html::decode(raw);
    if !text.contains('\n') {
        return text;
    }
    let lines: Vec<&str> = text.lines().collect();
    let n = lines.len();
    let mut out: Vec<String> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let mut l = l.replace('\t', " ");
        if i != 0 {
            l = l.trim_start().to_string();
        }
        if i != n - 1 {
            l = l.trim_end().to_string();
        }
        if !l.is_empty() {
            out.push(l);
        }
    }
    out.join(" ")
}

/// Splits code at a byte that is not inside brackets, strings or JSX.
pub fn split_top(code: &str, sep: u8) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    for at in top_level(code, |c, i| c.as_bytes()[i] == sep) {
        parts.push(&code[start..at]);
        start = at + 1;
    }
    parts.push(&code[start..]);
    parts
}

/// The indexes of `code` where `hit` is true, outside brackets, strings,
/// template literals, comments and JSX.
fn top_level(code: &str, hit: impl Fn(&str, usize) -> bool) -> Vec<usize> {
    let mut s = Scanner { src: code, base: 0 };
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut i = 0;
    let mut prev = Prev::Start;
    while i < bytes.len() {
        let c = bytes[i];
        if depth == 0 && hit(code, i) {
            out.push(i);
        }
        match c {
            b'"' | b'\'' => {
                i = s.skip_string(i);
                prev = Prev::Value;
                continue;
            }
            b'`' => {
                i = s.skip_template(i);
                prev = Prev::Value;
                continue;
            }
            b'/' if s.b(i + 1) == b'/' || s.b(i + 1) == b'*' => {
                i = s.skip_space(i);
                continue;
            }
            b'<' if prev != Prev::Value && (s.b(i + 1).is_ascii_alphabetic() || s.b(i + 1) == b'>') => {
                if let Some((_, end)) = s.element(i) {
                    i = end;
                    prev = Prev::Value;
                    continue;
                }
                prev = Prev::Op;
            }
            b'(' | b'[' | b'{' => {
                depth += 1;
                prev = Prev::Op;
            }
            b')' | b']' | b'}' => {
                depth -= 1;
                prev = Prev::Value;
            }
            c if c.is_ascii_alphanumeric() || c == b'_' || c == b'$' => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$') {
                    i += 1;
                }
                prev = if KEYWORDS_BEFORE_VALUE.contains(&&code[start..i]) { Prev::Op } else { Prev::Value };
                continue;
            }
            c if c.is_ascii_whitespace() => {}
            _ => prev = Prev::Op,
        }
        i += 1;
    }
    out
}

/// Removes brackets around the whole of `code`: `(<a/>)` is `<a/>`.
pub fn unparen(code: &str) -> &str {
    let mut c = code.trim();
    while c.starts_with('(') && c.ends_with(')') {
        let mut s = Scanner { src: c, base: 0 };
        let end = s.code_until(1, None, &mut Vec::new());
        if end != c.len() - 1 {
            break;
        }
        c = c[1..c.len() - 1].trim();
    }
    c
}

/// The JSX trees at the top of `code`, with their spans.
fn jsx_in(code: &str, base: usize) -> Vec<(usize, usize, JNode)> {
    let mut s = Scanner { src: code, base };
    let mut found = Vec::new();
    s.code_until(0, None, &mut found);
    found
}

/// What a `{...}` in JSX is. `None` for a comment.
pub fn classify(code: &str) -> Option<JExpr> {
    classify_at(code, 0)
}

/// The lines before `part`, a piece of `whole` that starts `base` lines into the file.
fn shift(whole: &str, part: &str, base: usize) -> usize {
    let at = (part.as_ptr() as usize).saturating_sub(whole.as_ptr() as usize).min(whole.len());
    base + whole[..at].bytes().filter(|&b| b == b'\n').count()
}

/// `classify` for code that starts `base` lines into its file.
fn classify_at(code: &str, base: usize) -> Option<JExpr> {
    let whole = code;
    let code = unparen(code);
    let base = shift(whole, code, base);
    if code.is_empty() {
        return None;
    }
    let found = jsx_in(code, base);
    if found.is_empty() {
        let stripped = Scanner { src: code, base: 0 }.skip_space(0);
        if stripped >= code.len() {
            return None;
        }
        return Some(JExpr::Plain(code.to_string()));
    }
    // the whole of it is one JSX tree
    if found.len() == 1 && found[0].0 == 0 && found[0].1 == code.len() {
        return Some(JExpr::Other { code: code.to_string(), parts: vec![found[0].2.clone()] });
    }
    // a choice: when ? a : b
    let q = top_level(code, |c, i| {
        let b = c.as_bytes();
        b[i] == b'?' && b.get(i + 1) != Some(&b'.') && b.get(i + 1) != Some(&b'?') && (i == 0 || b[i - 1] != b'?')
    });
    if let Some(&q) = q.first() {
        let rest = &code[q + 1..];
        // the `:` of this `?`: count nested choices
        let mut depth = 0;
        let mut colon = None;
        for at in top_level(rest, |c, i| {
            let b = c.as_bytes();
            (b[i] == b'?' && b.get(i + 1) != Some(&b'.') && b.get(i + 1) != Some(&b'?') && (i == 0 || b[i - 1] != b'?')) || b[i] == b':'
        }) {
            if rest.as_bytes()[at] == b'?' {
                depth += 1;
            } else if depth == 0 {
                colon = Some(at);
                break;
            } else {
                depth -= 1;
            }
        }
        if let Some(colon) = colon {
            let when = code[..q].trim().to_string();
            let then = branch(&rest[..colon], shift(code, &rest[..colon], base));
            let otherwise = branch(&rest[colon + 1..], shift(code, &rest[colon + 1..], base));
            return Some(JExpr::Cond { when, then: Box::new(then.unwrap_or(JNode::Fragment(Vec::new()))), otherwise: otherwise.map(Box::new) });
        }
    }
    // when && <a/>
    let first_jsx = found[0].0;
    let ands: Vec<usize> = top_level(code, |c, i| c[i..].starts_with("&&")).into_iter().filter(|&a| a < first_jsx).collect();
    if let Some(&last) = ands.last() {
        let when = code[..last].trim().to_string();
        if let Some(then) = branch(&code[last + 2..], shift(code, &code[last + 2..], base)) {
            return Some(JExpr::Cond { when, then: Box::new(then), otherwise: None });
        }
    }
    // list.map((item, i) => <row/>)
    if let Some(m) = map_call(code, base) {
        return Some(m);
    }
    Some(JExpr::Other { code: code.to_string(), parts: found.into_iter().map(|f| f.2).collect() })
}

/// A branch of a choice: JSX, another choice, or a value (`None` for
/// `null`, `undefined`, `false`, `""`).
fn branch(code: &str, base: usize) -> Option<JNode> {
    let c = unparen(code);
    if matches!(c, "null" | "undefined" | "false" | "\"\"" | "''" | "") {
        return None;
    }
    classify_at(c, shift(code, c, base)).map(|e| match e {
        JExpr::Other { parts, code } if parts.len() == 1 && unparen(&code).starts_with('<') => parts.into_iter().next().unwrap(),
        e => JNode::Expr(e),
    })
}

/// `list.map((item, index) => body)` at the top of `code`.
fn map_call(code: &str, base: usize) -> Option<JExpr> {
    let at = top_level(code, |c, i| c[i..].starts_with(".map(")).into_iter().next_back()?;
    // the map's call must run to the end of the code
    let open = at + 4;
    let mut s = Scanner { src: code, base: 0 };
    let close = s.code_until(open + 1, None, &mut Vec::new());
    if code[close + 1..].trim() != "" {
        return None;
    }
    let list = code[..at].trim().trim_end_matches('?').to_string();
    let arg = code[open + 1..close].trim();
    let arrow = top_level(arg, |c, i| c[i..].starts_with("=>")).into_iter().next()?;
    let params = unparen(arg[..arrow].trim());
    let mut item = None;
    let mut fields = Vec::new();
    let mut index = None;
    let parts = split_top(params, b',');
    if let Some(first) = parts.first() {
        let first = first.trim();
        let first = first.split(':').next().unwrap_or(first).trim();
        if first.starts_with('{') {
            let inner = first.trim_start_matches('{').trim_end_matches('}');
            for f in split_top(inner, b',') {
                let n: String = f.trim().chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                if !n.is_empty() {
                    fields.push(n);
                }
            }
        } else if !first.is_empty() {
            item = Some(first.to_string());
        }
    }
    if let Some(second) = parts.get(1) {
        let n: String = second.trim().chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        if !n.is_empty() {
            index = Some(n);
        }
    }
    let body_code = arg[arrow + 2..].trim();
    let body = if body_code.starts_with('{') {
        // a block: the JSX of its `return`
        let found = jsx_in(body_code, shift(code, body_code, base));
        found.into_iter().next().map(|f| f.2)?
    } else {
        branch(body_code, shift(code, body_code, base))?
    };
    Some(JExpr::Map { list, item, fields, index, body: Box::new(body) })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r#"
import { useState } from "react";

function Row({ task, onToggle }: { task: Task; onToggle: (id: number) => void }) {
  const cls = task.done ? "row done" : "row";
  return (
    <li className={cls}>
      <span className="title">{task.title}</span>
      {task.due && <small className="due">due {task.due}</small>}
      <button onClick={() => onToggle(task.id)}>Don't</button>
    </li>
  );
}

export const List = ({ items }: Props) => {
  const n = useState<number>(0);
  return <ul className="list">{items.map((t, i) => <Row key={t.id} task={t} onToggle={toggle} />)}</ul>;
};
"#;

    #[test]
    fn finds_components_and_their_jsx() {
        let s = Source::read("x.tsx", SRC);
        let names: Vec<_> = s.funcs.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&"Row") && names.contains(&"List"), "{names:?}");
        let row = s.funcs.iter().find(|f| f.name == "Row").unwrap();
        assert_eq!(row.params, ["task", "onToggle"]);
        assert!(row.destructured);
        let roots = s.component_roots("Row");
        assert_eq!(roots.len(), 1);
        let JNode::Elem(li) = &roots[0].node else { panic!() };
        assert_eq!(li.tag, "li");
        assert!(matches!(li.attr("className"), Some(JAttr::Expr(e)) if e == "cls"));
        assert_eq!(s.consts["cls"][0].1, r#"task.done ? "row done" : "row""#);
        // the span, the condition, the button
        assert_eq!(li.children.len(), 3);
        assert!(matches!(&li.children[1], JNode::Expr(JExpr::Cond { when, .. }) if when == "task.due"));
        let JNode::Elem(b) = &li.children[2] else { panic!() };
        assert!(matches!(&b.children[0], JNode::Text(t) if t == "Don't"));
    }

    #[test]
    fn finds_a_map() {
        let s = Source::read("x.tsx", SRC);
        let roots = s.component_roots("List");
        let JNode::Elem(ul) = &roots[0].node else { panic!("{:?}", roots) };
        let JNode::Expr(JExpr::Map { list, item, index, body, .. }) = &ul.children[0] else { panic!("{:?}", ul.children) };
        assert_eq!(list, "items");
        assert_eq!(item.as_deref(), Some("t"));
        assert_eq!(index.as_deref(), Some("i"));
        assert!(matches!(&**body, JNode::Elem(e) if e.tag == "Row"));
    }

    #[test]
    fn a_choice_with_two_trees() {
        let e = classify(r#"open ? <b className="x">on</b> : <i>off</i>"#).unwrap();
        let JExpr::Cond { when, then, otherwise } = e else { panic!() };
        assert_eq!(when, "open");
        assert!(matches!(&*then, JNode::Elem(e) if e.tag == "b"));
        assert!(matches!(otherwise.as_deref(), Some(JNode::Elem(e)) if e.tag == "i"));
        assert!(classify("/* a comment */").is_none());
        assert!(matches!(classify("a < b ? 1 : 2"), Some(JExpr::Plain(_))));
    }

    #[test]
    fn jsx_in_braces_has_the_lines_of_the_file() {
        let s = Source::read("x.tsx", SRC);
        let roots = s.component_roots("Row");
        let JNode::Elem(li) = &roots[0].node else { panic!() };
        let JNode::Expr(JExpr::Cond { then, .. }) = &li.children[1] else { panic!() };
        let JNode::Elem(small) = &**then else { panic!() };
        assert_eq!(small.line, 9);
    }

    #[test]
    fn text_follows_react() {
        assert_eq!(jsx_text("\n      Hello\n      world  \n    "), "Hello world");
        assert_eq!(jsx_text(" of "), " of ");
    }
}
