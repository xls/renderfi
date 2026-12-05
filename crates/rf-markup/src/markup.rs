//! The markup parser (an HTML subset).
//!
//! Whitespace rule, in order:
//! 1. Each run of ASCII whitespace (space, tab, CR, LF, form feed) in text
//!    becomes one space. Comments and `<style>` elements do not split a run
//!    of text: `a <!-- c --> b` is the single text "a b".
//! 2. Text that is only whitespace is dropped, except between two sibling
//!    elements, where it becomes one space " ". That keeps the space in
//!    `<b>a</b> <i>b</i>`; containers that do not show text ignore it.
//! 3. The first child of a parent (or the first top-level node) loses its
//!    leading space if it is text; the last child loses its trailing space.
//!    Space between a text and a sibling element is kept: in
//!    `<p>Hi <b>you</b> there</p>` the texts are "Hi " and " there".
//!    In HTML (see [`crate::ParseOptions::html`]) the spaces collapse as in
//!    CSS instead, along the flow of the text across inline elements: a
//!    space is dropped at the start and the end of a line (at the edges
//!    of a block, around a `<br>`) and after another space; the space at
//!    the start or the end of an inline element (`<b> more</b>`) stays.
//!
//! Characters written as entities (`&nbsp;`, `&#32;`) are never collapsed or
//! trimmed.
//!    The text in an HTML `<pre>` keeps its spaces and line breaks (but for
//!    a line break right after `<pre>`).
//! 4. The content of a `<textarea>` is kept as written, as in HTML: every
//!    space and line break stays, tags inside are text, entities are
//!    decoded, and only a line break right after `<textarea>` is dropped.
//! 5. The content of a `<math>` is MathML, another language (as in HTML):
//!    it is kept as written, tags and entities too, as the element's text.
//!    A widget for `math` reads it (the `rf-math` crate).

use crate::css::{parse_declarations_at, parse_stylesheet_at};
use crate::cursor::{Cursor, MAX_DIAGNOSTICS, diag, is_ws};
use crate::{Attr, AttrSpan, AttrValue, Diagnostic, DocSpans, Document, MarkupNode, NodeKind, NodeSpan, ParseOptions, Pos, Span, Stylesheet};

pub(crate) fn parse(src: &str, options: ParseOptions, limits: &crate::ParseLimits) -> Result<Document, Vec<Diagnostic>> {
    let mut p = Parser {
        limits: crate::ParseLimits { depth: limits.depth.min(crate::MAX_DEPTH), ..*limits },
        style_bytes: 0,
        stop: false,
        c: Cursor::new(src, Pos { line: 1, col: 1 }),
        doc: Document::default(),
        diags: Vec::new(),
        stack: Vec::new(),
        text: TextBuf::default(),
        text_edges: Vec::new(),
        spans: options.spans.then(DocSpans::default),
        value_span: Span::default(),
        html: options.html,
        html_bindings: options.bindings,
        values: options.values,
        defer_flow: options.defer_flow,
    };
    p.run();
    p.doc.spans = p.spans.map(Box::new);
    if p.diags.is_empty() { Ok(p.doc) } else { Err(p.diags) }
}

struct Open {
    node: usize,
    tag: String,
    pos: Pos,
}

/// Text collected since the last tag, already whitespace-collapsed.
#[derive(Default)]
struct TextBuf {
    s: String,
    /// Position of the first non-whitespace char.
    pos: Option<Pos>,
    /// The last char pushed is a collapsed space.
    last_space: bool,
    /// The first char is a collapsed space.
    first_space: bool,
    /// The bytes from the first to the last char that is not white space.
    span: Option<Span>,
    /// A `{` as written: the text has bindings.
    braces: bool,
    /// A brace from a character reference (`&#123;`): it is text.
    escaped: bool,
    /// Text of a `<pre>` was read (its first line break is dropped).
    pre_started: bool,
}

impl TextBuf {
    /// A white space character `ch`. A run of them is one space; in HTML
    /// (`breaks`) a run with a line break in it is one line break, which
    /// the engine shows as a space unless `white-space` keeps line breaks
    /// (`pre-line`, `pre-wrap`).
    fn push_ws(&mut self, ch: char, breaks: bool) {
        if !self.last_space {
            self.first_space |= self.s.is_empty();
            self.s.push(' ');
            self.last_space = true;
        }
        if breaks && ch == '\n' && self.s.ends_with(' ') {
            self.s.pop();
            self.s.push('\n');
        }
    }

    fn push(&mut self, ch: char, pos: Pos) {
        self.braces |= ch == '{';
        self.s.push(ch);
        self.last_space = false;
        self.pos.get_or_insert(pos);
    }
}

struct Parser<'a> {
    /// HTML rules for void elements and `<!DOCTYPE>` (`ParseOptions::html`).
    html: bool,
    /// HTML only: `{...}` in text is a binding (`<link rel="preset"
    /// href="html" bindings>`). Without it a brace in the text of an HTML
    /// page is text, as in HTML: a code sample or JSON shows as written.
    html_bindings: bool,
    /// The engine's check of `@property` initial values (`ParseOptions::values`).
    values: Option<crate::ValueCheck>,
    /// `ParseOptions::defer_flow`.
    defer_flow: bool,
    limits: crate::ParseLimits,
    /// Bytes of CSS seen in `<style>` elements.
    style_bytes: usize,
    /// A limit was passed: parsing ends.
    stop: bool,
    c: Cursor<'a>,
    doc: Document,
    diags: Vec<Diagnostic>,
    stack: Vec<Open>,
    text: TextBuf,
    /// For text nodes: (starts with a collapsed space, ends with one).
    /// Spaces written as entities are not collapsed, so they are not trimmed.
    text_edges: Vec<(usize, bool, bool)>,
    /// The byte spans of the nodes so far, when they are kept.
    spans: Option<DocSpans>,
    /// The span of the attribute value read last.
    value_span: Span,
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic()
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

const ENTITIES: &str = "&amp; &lt; &gt; &quot; &apos; &nbsp; &#NN; &#xNN;";

impl<'a> Parser<'a> {
    fn error(&mut self, pos: Pos, msg: impl Into<String>) {
        if self.diags.len() < MAX_DIAGNOSTICS {
            self.diags.push(diag(pos, msg));
        }
    }

    fn run(&mut self) {
        while !self.c.eof() && self.diags.len() < MAX_DIAGNOSTICS && !self.stop {
            let pos = self.c.pos();
            let (at, chars) = (self.c.i, self.text.s.len());
            self.step(pos);
            // text grew by something that is not white space: its span grows
            if self.spans.is_some() && self.text.s.len() > chars && !self.text.last_space {
                let start = self.text.span.map_or(at, |s| s.start as usize);
                self.text.span = Some(Span::new(start, self.c.i));
            }
        }
        self.flush_text(false);
        if self.diags.len() < MAX_DIAGNOSTICS && !self.stop {
            let open = std::mem::take(&mut self.stack);
            for o in open {
                self.error(
                    o.pos,
                    format!(
                        "unclosed <{t}> opened at {}:{}; add </{t}> (or write <{t}/> if it has no children)",
                        o.pos.line,
                        o.pos.col,
                        t = o.tag
                    ),
                );
            }
        }
        if self.html {
            self.collapse_flow();
        } else {
            self.trim_edges();
        }
    }

    /// One piece of the input at the cursor: a comment, a tag, an entity
    /// or one char of text.
    fn step(&mut self, pos: Pos) {
        if self.c.starts_with("<!--") {
            self.comment();
        } else if self.c.starts_with("</") {
            self.close_tag();
        } else if self.c.rest().get(..9).is_some_and(|d| d.eq_ignore_ascii_case("<!doctype")) {
            self.skip_past('>');
        } else if self.c.starts_with("<!") {
            self.error(pos, "'<!' declarations (like <!DOCTYPE>) are not supported; remove it");
            self.skip_past('>');
        } else if self.c.starts_with("<") {
            if self.c.peek_byte_at(1).is_some_and(|b| is_name_start(b as char)) {
                self.open_tag();
            } else {
                self.error(pos, "'<' must start a tag like <box>; write &lt; for a literal '<'");
                self.c.bump();
                self.text.push('<', pos);
            }
        } else if self.c.starts_with("&") {
            if let Some(ch) = self.entity() {
                // a brace written as a character reference is text, not a binding
                match crate::escape_brace(ch) {
                    Some(e) => {
                        self.text.push(e, pos);
                        self.text.escaped = true;
                    }
                    None => self.text.push(ch, pos),
                }
            }
        } else if let Some(ch) = self.c.bump() {
            // (in HTML a `<pre>` keeps its spaces and line breaks as written,
            // but for a line break right after `<pre>`)
            let pre = is_ws(ch) && self.html && self.stack.iter().any(|o| o.tag.eq_ignore_ascii_case("pre"));
            if pre {
                let first = self.text.s.is_empty() && self.stack.last().is_some_and(|o| o.tag.eq_ignore_ascii_case("pre") && self.doc.nodes[o.node].children.is_empty());
                if !(first && ch == '\n' && !self.text.pre_started) {
                    self.text.push(ch, pos);
                }
                self.text.pre_started = true;
            } else if is_ws(ch) {
                self.text.push_ws(ch, self.html);
            } else {
                self.text.push(ch, pos);
            }
        }
    }

    fn skip_past(&mut self, ch: char) {
        match self.c.rest().find(ch) {
            Some(n) => self.c.advance_to(self.c.i + n + ch.len_utf8()),
            None => self.c.advance_to(self.c.src.len()),
        }
    }

    fn comment(&mut self) {
        let pos = self.c.pos();
        match self.c.rest()[4..].find("-->") {
            Some(n) => self.c.advance_to(self.c.i + 4 + n + 3),
            None => {
                self.error(pos, "unclosed comment; add -->");
                self.c.advance_to(self.c.src.len());
            }
        }
    }

    /// A tag or attribute name. One `:` may join two parts (`mylib:card`,
    /// `xlink:href`): packages name their types that way.
    fn read_name(&mut self) -> String {
        let rest = self.c.rest();
        let mut end = rest.find(|c: char| !is_name_char(c)).unwrap_or(rest.len());
        if rest[end..].starts_with(':') && end > 0 && rest[end + 1..].starts_with(is_name_start) {
            let more = &rest[end + 1..];
            end += 1 + more.find(|c: char| !is_name_char(c)).unwrap_or(more.len());
        }
        self.c.advance_to(self.c.i + end);
        // (the name of a custom property keeps its case, as in CSS)
        if rest.starts_with("--") { rest[..end].to_string() } else { rest[..end].to_ascii_lowercase() }
    }

    /// Decode an entity at the cursor (`&...;`). Reports bad ones and returns
    /// `None` after pushing nothing; the raw text is then skipped.
    fn entity(&mut self) -> Option<char> {
        let pos = self.c.pos();
        let rest = self.c.rest();
        let body_len = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '#')).unwrap_or(rest.len() - 1);
        if body_len == 0 || rest.as_bytes().get(1 + body_len) != Some(&b';') {
            self.c.bump();
            self.error(pos, "a bare '&' is not allowed; write &amp; for a literal '&'");
            return None;
        }
        let body = &rest[1..1 + body_len];
        self.c.advance_to(self.c.i + body_len + 2);
        let ch = match body {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            _ => {
                if let Some(num) = body.strip_prefix('#') {
                    let n = match num.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok(),
                        None => num.parse::<u32>().ok(),
                    };
                    match n.filter(|&n| n != 0).and_then(char::from_u32) {
                        Some(ch) => Some(ch),
                        None => {
                            self.error(pos, format!("'&{body};' is not a valid character reference"));
                            return None;
                        }
                    }
                } else {
                    None
                }
            }
        };
        if ch.is_none() {
            self.error(pos, format!("unknown entity '&{body};'; supported: {ENTITIES}"));
        }
        ch
    }

    /// End the current text run. `before_element`: an element follows.
    fn flush_text(&mut self, before_element: bool) {
        let mut t = std::mem::take(&mut self.text);
        // in a text with `text-args`, `{name}` is a placeholder of the
        // arguments (the language tables use the same form), not a binding
        if t.braces
            && let Some(open) = self.stack.last()
            && let NodeKind::Element { attrs, .. } = &self.doc.nodes[open.node].kind
            && attrs.iter().any(|a| a.name == "text-args")
        {
            t.braces = false;
            t.escaped = true;
        }
        // (an HTML page: braces are text, unless the page asks for bindings)
        if t.braces && self.html && !self.html_bindings {
            t.braces = false;
            t.escaped = true;
        }
        if t.escaped && !t.braces {
            t.s = crate::plain_text(&t.s).into_owned();
        }
        match t.pos {
            Some(pos) => {
                if t.braces && !balanced(&t.s) {
                    self.error(pos, "a '{' in text starts a binding like {user.name} and needs its '}'; write &#123; for a brace as text");
                    t.braces = false;
                }
                let idx = self.add_node(NodeKind::Text(t.s), pos);
                self.doc.nodes[idx].dynamic = t.braces;
                self.text_edges.push((idx, t.first_space, t.last_space));
                self.doc.nodes[idx].edge = crate::EDGE_KNOWN | if t.first_space { crate::EDGE_LEAD } else { 0 } | if t.last_space { crate::EDGE_TRAIL } else { 0 };
                if let (Some(spans), Some(span)) = (&mut self.spans, t.span) {
                    spans.nodes[idx].node = span;
                }
            }
            // only whitespace: keep one space between two sibling elements (rule 2)
            None if (t.s == " " || t.s == "\n") && before_element && self.has_children() => {
                t.s = " ".into();
                let pos = self.c.pos();
                self.add_node(NodeKind::Text(t.s), pos);
            }
            None => {}
        }
    }

    /// Does the currently open element (or the top level) have children yet?
    fn has_children(&self) -> bool {
        match self.stack.last() {
            Some(o) => !self.doc.nodes[o.node].children.is_empty(),
            None => !self.doc.roots.is_empty(),
        }
    }

    /// A limit was passed: report it and end the parse.
    fn over_limit(&mut self, pos: Pos, msg: String) {
        if !self.stop {
            self.stop = true;
            // (this one is always reported, also after many other errors)
            self.diags.truncate(MAX_DIAGNOSTICS - 1);
            self.diags.push(diag(pos, msg));
        }
    }

    fn add_node(&mut self, kind: NodeKind, pos: Pos) -> usize {
        if self.doc.nodes.len() >= self.limits.nodes {
            self.over_limit(pos, format!("the document has more than {} nodes (the limit for this document)", self.limits.nodes));
        }
        let idx = self.doc.nodes.len();
        let parent = self.stack.last().map(|o| o.node);
        self.doc.nodes.push(MarkupNode { kind, children: Vec::new(), parent, pos, dynamic: false, edge: 0, site: 0 });
        if let Some(spans) = &mut self.spans {
            // (the caller fills in the spans it knows)
            spans.nodes.push(NodeSpan { first_attr: spans.attrs.len() as u32, ..NodeSpan::default() });
        }
        match parent {
            Some(p) => self.doc.nodes[p].children.push(idx),
            None => self.doc.roots.push(idx),
        }
        idx
    }

    fn open_tag(&mut self) {
        let pos = self.c.pos();
        let tag_start = self.c.i;
        self.c.bump(); // '<'
        let tag = self.read_name();
        let mut attrs: Vec<Attr> = Vec::new();
        let mut attr_spans: Vec<AttrSpan> = Vec::new();
        let errors_before = self.diags.len();
        let mut after_bad_char = false;
        let self_closing;
        loop {
            let had_ws = self.c.skip_ws();
            let apos = self.c.pos();
            if self.c.eat("/>") {
                self_closing = true;
                break;
            }
            if self.c.eat(">") {
                // HTML: these elements never have content
                self_closing = self.html && is_void(&tag);
                break;
            }
            match self.c.peek() {
                None => {
                    // An unclosed quote or binding already explains this.
                    if self.diags.len() == errors_before {
                        self.error(pos, format!("unclosed tag <{tag}: the input ended before '>'"));
                    }
                    return;
                }
                // (`--gap="8px"`: a custom property of the element's own style)
                Some(ch) if is_name_start(ch) || (ch == '-' && self.c.rest().starts_with("--") && self.c.rest()[2..].starts_with(is_name_start)) => {
                    if !had_ws && !after_bad_char {
                        self.error(apos, format!("missing space before attribute in <{tag}>"));
                    }
                    let attr_start = self.c.i;
                    let name = self.read_name();
                    let value = self.attr_value(&tag, &name);
                    if attrs.iter().any(|a| a.name == name) {
                        self.error(apos, format!("duplicate attribute '{name}' in <{tag}>; keep only one"));
                    } else if let Some(value) = value {
                        attrs.push(Attr { name, value, pos: apos });
                        if self.spans.is_some() {
                            attr_spans.push(AttrSpan { attr: Span::new(attr_start, self.c.i), value: self.value_span });
                        }
                    }
                    after_bad_char = false;
                }
                Some(ch) => {
                    self.error(
                        apos,
                        format!("unexpected '{ch}' in <{tag}>; attribute names use letters, digits, '-' and '_'"),
                    );
                    self.c.bump();
                    after_bad_char = true;
                }
            }
        }
        match tag.as_str() {
            "script" => self.script(pos, attrs, self_closing),
            "style" => {
                let scoped = attrs.iter().any(|a| a.name == "scoped" && a.value == AttrValue::Flag);
                if attrs.len() > scoped as usize {
                    self.error(pos, "<style> takes no attributes but scoped");
                }
                if scoped {
                    // a component's own rules (see Document::scoped)
                    match self.stack.iter().rev().find(|o| o.tag == "component") {
                        Some(o) => self.doc.scoped.push((self.doc.stylesheets.len(), o.node)),
                        None => self.error(pos, "<style scoped> must be inside a <component>"),
                    }
                }
                if self_closing {
                    self.doc.stylesheets.push(Stylesheet::default());
                } else {
                    let (css, css_pos) = self.raw_text("style", pos);
                    self.style_bytes = self.style_bytes.saturating_add(css.len());
                    if self.style_bytes > self.limits.style_bytes {
                        self.over_limit(pos, format!("the <style> elements hold more than {} bytes of CSS (the limit for this document)", self.limits.style_bytes));
                        return;
                    }
                    // spans of the rules count from the start of this file
                    let offset = self.spans.as_ref().map(|_| (css.as_ptr() as usize - self.c.src.as_ptr() as usize) as u32);
                    let (sheet, diags) = parse_stylesheet_at(css, css_pos, offset, self.values);
                    self.doc.stylesheets.push(sheet);
                    for d in diags {
                        self.error(d.pos, d.message);
                    }
                }
            }
            "link" => self.link(pos, attrs, self_closing),
            _ => {
                // (an HTML page: the engine leaves out a declaration that
                // cannot be read, with a warning, as a browser does)
                let html = self.html;
                for a in attrs.iter().filter(|_| !html) {
                    if a.name == "style"
                        && let AttrValue::String(s) = &a.value
                    {
                        // `style="..."` starts after the quote.
                        let vpos = Pos { line: a.pos.line, col: a.pos.col + 7 };
                        for d in parse_declarations_at(s, vpos).1 {
                            self.error(d.pos, format!("in style attribute: {}", d.message));
                        }
                    }
                }
                self.flush_text(true);
                let tag_end = self.c.i;
                let node = self.add_node(NodeKind::Element { tag: tag.clone(), attrs }, pos);
                if !self_closing && self.stack.len() >= self.limits.depth {
                    self.over_limit(pos, format!("elements are nested more than {} deep", self.limits.depth));
                    return;
                }
                if let Some(spans) = &mut self.spans {
                    let open = Span::new(tag_start, tag_end);
                    (spans.nodes[node].open, spans.nodes[node].node) = (open, open);
                    spans.attrs.extend(attr_spans);
                }
                if !self_closing {
                    self.stack.push(Open { node, tag, pos });
                    let raw = self.stack.last().map(|o| o.tag == "textarea").filter(|&t| t || self.stack.last().is_some_and(|o| o.tag == "math"));
                    if let Some(textarea) = raw {
                        // its content is text as written (rules 4 and 5)
                        let text_start = self.c.i;
                        let (text, tpos) = if textarea {
                            self.rcdata("textarea", pos)
                        } else {
                            let (text, tpos) = self.raw_text("math", pos);
                            (text.trim().to_string(), tpos)
                        };
                        if !text.is_empty() {
                            let t = self.add_node(NodeKind::Text(text), tpos);
                            if let Some(spans) = &mut self.spans {
                                spans.nodes[t].node = Span::new(text_start, self.c.i);
                            }
                        }
                        self.stack.pop();
                        self.end_node(node);
                    }
                }
            }
        }
    }

    /// `<script type="text/x" src="file">text</script>`: a script section.
    /// The parser runs nothing: it keeps the type, the text as written and
    /// where it starts (`Document::scripts`). Like `<style>`, the element
    /// makes no node and does not split a run of text.
    fn script(&mut self, pos: Pos, attrs: Vec<Attr>, self_closing: bool) {
        let (mut mime, mut src, mut timing) = (String::new(), None, crate::ScriptTiming::Now);
        for a in &attrs {
            match (a.name.as_str(), &a.value) {
                ("type", AttrValue::String(t)) => mime = t.trim().to_ascii_lowercase(),
                ("src", AttrValue::String(f)) if !f.trim().is_empty() => src = Some(f.trim().to_string()),
                ("src", _) => self.error(a.pos, "<script src> needs a file: src=\"file\""),
                ("type", _) => self.error(a.pos, "<script type> needs a MIME type: type=\"text/angelscript\""),
                // the web's words for when a script runs (async wins, as on the web)
                ("defer", _) if timing != crate::ScriptTiming::Async => timing = crate::ScriptTiming::Defer,
                ("defer", _) => {}
                ("async", _) => timing = crate::ScriptTiming::Async,
                // (an HTML page has more: crossorigin, nomodule ...)
                _ if self.html => {}
                _ => self.error(a.pos, format!("unknown attribute '{}' in <script>; it takes type, src, defer and async", a.name)),
            }
        }
        let component = self.stack.iter().rev().find(|o| o.tag == "component").map(|o| o.node);
        let (text, text_pos) = if self_closing { ("", pos) } else { self.raw_text("script", pos) };
        if src.is_some() && !text.trim().is_empty() {
            self.error(pos, "a <script> with src takes its text from the file: remove the text inside it, or remove src");
        }
        let start = if self_closing { self.c.i } else { text.as_ptr() as usize - self.c.src.as_ptr() as usize };
        self.doc.scripts.push(crate::ScriptBlock { mime, src, text: text.to_string(), pos: text_pos, tag_pos: pos, component, span: Span::new(start, start + text.len()), timing });
    }

    /// `<link rel="stylesheet" href="file.css"/>`: a stylesheet with one
    /// import, in document order with the `<style>` blocks.
    fn link(&mut self, pos: Pos, attrs: Vec<Attr>, self_closing: bool) {
        let get = |name: &str| {
            attrs.iter().find(|a| a.name == name).and_then(|a| match &a.value {
                AttrValue::String(s) => Some(s.clone()),
                _ => None,
            })
        };
        if !self_closing {
            // <link> is a void element: allow an optional </link> right after it
            let save = self.c.clone();
            self.c.skip_ws();
            if !self.c.eat("</link>") {
                self.c = save;
            }
        }
        if get("rel").as_deref() == Some("component") {
            for a in &attrs {
                if !matches!(a.name.as_str(), "rel" | "href" | "name") {
                    self.error(a.pos, format!("unknown attribute '{}' in <link rel=\"component\">; it takes rel, href and name", a.name));
                }
            }
            match get("href").filter(|h| !h.trim().is_empty()) {
                Some(href) => {
                    let name = get("name").map(|n| n.trim().to_ascii_lowercase());
                    self.doc.component_links.push(crate::ComponentLink { href: href.trim().to_string(), name, pos });
                }
                None => self.error(pos, "<link rel=\"component\"> needs href=\"file.rfml\""),
            }
            return;
        }
        if get("rel").as_deref() == Some("components") {
            match get("href").filter(|h| !h.trim().is_empty()) {
                Some(href) => self.doc.component_dirs.push((href.trim().to_string(), pos)),
                None => self.error(pos, "<link rel=\"components\"> needs href=\"folder/\": a tag that is no element is looked up there as <folder>/<tag>.rfml"),
            }
            return;
        }
        if get("rel").as_deref() == Some("preset") {
            match get("href").as_deref().map(str::trim) {
                Some("html") => {
                    (self.html, self.doc.html) = (true, true);
                    self.html_bindings |= attrs.iter().any(|a| a.name == "bindings");
                    self.doc.bindings = self.html_bindings;
                }
                other => self.error(pos, format!("<link rel=\"preset\"> needs href=\"html\" (the only preset), found '{}'", other.unwrap_or(""))),
            }
            return;
        }
        if get("rel").as_deref() != Some("stylesheet") {
            // (an HTML page has icons, preloads, manifests: left out)
            if self.html {
                let rel = get("rel").unwrap_or_default();
                self.doc.warnings.push(Diagnostic { pos, message: format!("<link rel=\"{rel}\"> is left out: only rel=\"stylesheet\", rel=\"component\" and rel=\"preset\" do something") });
            } else {
                self.error(pos, "<link> needs rel=\"stylesheet\", rel=\"component\" or rel=\"preset\" (other links are not supported)");
            }
            return;
        }
        for a in &attrs {
            if !matches!(a.name.as_str(), "rel" | "href" | "on-load" | "on-error") {
                let message = format!("unknown attribute '{}' in <link>; it takes rel, href, on-load and on-error", a.name);
                // (an HTML page's `media`, `crossorigin`, `integrity`: left out)
                if self.html {
                    self.doc.warnings.push(Diagnostic { pos: a.pos, message: format!("{message}; it is left out") });
                } else {
                    self.error(a.pos, message);
                }
            }
        }
        match get("href").filter(|h| !h.trim().is_empty()) {
            Some(href) => {
                let import = crate::Import { href: href.trim().to_string(), pos, on_load: get("on-load"), on_error: get("on-error"), ..Default::default() };
                self.doc.stylesheets.push(Stylesheet { imports: vec![import], ..Default::default() });
            }
            None => self.error(pos, "<link> needs href=\"file.css\""),
        }
    }

    /// The content of an element like `<textarea>`, read as HTML reads it:
    /// text up to `</tag>` with entities decoded and every space and line
    /// break kept; tags inside are text. A line break right after the start
    /// tag is dropped, and CR LF or CR becomes LF.
    fn rcdata(&mut self, tag: &str, open: Pos) -> (String, Pos) {
        let pos = self.c.pos();
        let close = format!("</{tag}");
        let mut s = String::new();
        loop {
            let rest = self.c.rest();
            if rest.is_empty() {
                self.error(open, format!("unclosed <{tag}> opened at {}:{}; add </{tag}>", open.line, open.col));
                break;
            }
            let closes = rest.as_bytes().get(..close.len()).is_some_and(|b| b.eq_ignore_ascii_case(close.as_bytes()));
            if closes && !rest[close.len()..].starts_with(is_name_char) {
                self.c.advance_to(self.c.i + close.len());
                self.c.skip_ws();
                if !self.c.eat(">") {
                    self.error(self.c.pos(), format!("expected '>' to end </{tag}>"));
                    self.skip_past('>');
                }
                break;
            }
            if rest.starts_with('&') {
                if let Some(ch) = self.entity() {
                    s.push(ch);
                }
            } else if let Some(ch) = self.c.bump() {
                s.push(ch);
            }
        }
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        match s.strip_prefix('\n') {
            Some(rest) => (rest.to_string(), Pos { line: pos.line + 1, col: 1 }),
            None => (s, pos),
        }
    }

    /// Read raw text up to `</tag>` (case-insensitive) and consume the close
    /// tag. Returns the text and its start position.
    fn raw_text(&mut self, tag: &str, open: Pos) -> (&'a str, Pos) {
        let start = self.c.i;
        let pos = self.c.pos();
        let rest = self.c.rest();
        let close = format!("</{tag}");
        let lower = rest.to_ascii_lowercase();
        let found = lower
            .match_indices(&close)
            .map(|(i, _)| i)
            .find(|&i| !rest[i + close.len()..].starts_with(|c: char| is_name_char(c)));
        match found {
            Some(n) => {
                self.c.advance_to(start + n);
                let text = &self.c.src[start..start + n];
                self.c.advance_to(self.c.i + close.len());
                self.c.skip_ws();
                if !self.c.eat(">") {
                    self.error(self.c.pos(), format!("expected '>' to end </{tag}>"));
                    self.skip_past('>');
                }
                (text, pos)
            }
            None => {
                self.error(open, format!("unclosed <{tag}> opened at {}:{}; add </{tag}>", open.line, open.col));
                self.c.advance_to(self.c.src.len());
                (&self.c.src[start..], pos)
            }
        }
    }

    /// The element `node` ends at the cursor (after its end tag).
    fn end_node(&mut self, node: usize) {
        if let Some(spans) = &mut self.spans {
            spans.nodes[node].node.end = self.c.i as u32;
        }
    }

    /// Parse `="..."`, `='...'`, `={...}` or nothing (a flag). The span of
    /// the value (without quotes or braces) goes to `value_span`.
    fn attr_value(&mut self, tag: &str, name: &str) -> Option<AttrValue> {
        let value = self.read_attr_value(tag, name);
        if self.spans.is_some() {
            let end = self.c.i;
            self.value_span = match &value {
                // inside the quotes or braces, which end at the cursor
                Some(AttrValue::String(_) | AttrValue::Binding(_)) if matches!(self.c.src.as_bytes()[end - 1], b'"' | b'\'' | b'}') => {
                    let open = match self.c.src.as_bytes()[end - 1] {
                        b'}' => self.c.src[..end].rfind("={").map(|i| i + 2),
                        q => self.c.src[..end - 1].rfind(q as char).map(|i| i + 1),
                    };
                    Span::new(open.unwrap_or(end - 1).min(end - 1), end - 1)
                }
                _ => Span::new(end, end),
            };
        }
        value
    }

    fn read_attr_value(&mut self, tag: &str, name: &str) -> Option<AttrValue> {
        let save = self.c.clone();
        self.c.skip_ws();
        if !self.c.eat("=") {
            self.c = save;
            return Some(AttrValue::Flag);
        }
        self.c.skip_ws();
        let pos = self.c.pos();
        match self.c.peek() {
            Some(q @ ('"' | '\'')) => {
                self.c.bump();
                let mut s = String::new();
                loop {
                    match self.c.peek() {
                        None => {
                            self.error(pos, format!("unclosed {q} in attribute '{name}' of <{tag}>; add {q}"));
                            return None;
                        }
                        Some(ch) if ch == q => {
                            self.c.bump();
                            return Some(AttrValue::String(s));
                        }
                        Some('&') => {
                            if let Some(ch) = self.entity() {
                                s.push(ch);
                            }
                        }
                        Some(ch) => {
                            self.c.bump();
                            s.push(ch);
                        }
                    }
                }
            }
            Some('{') => self.binding(name).map(AttrValue::Binding),
            _ => {
                let rest = self.c.rest();
                let end = rest
                    .find(|c: char| is_ws(c) || c == '>' || c == '"' || c == '\'' || c == '<')
                    .unwrap_or(rest.len());
                let end = if rest[..end].ends_with('/') && rest[end..].starts_with('>') { end - 1 } else { end };
                let v = &rest[..end];
                if v.is_empty() {
                    self.error(pos, format!("missing value after '{name}='; write {name}=\"...\""));
                } else {
                    self.error(pos, format!("attribute values must be quoted; write {name}=\"{v}\""));
                }
                self.c.advance_to(self.c.i + end);
                Some(AttrValue::String(v.to_string()))
            }
        }
    }

    /// Read `{ ... }` with nested braces and quoted strings. Returns the
    /// text between the outer braces, unchanged.
    fn binding(&mut self, name: &str) -> Option<String> {
        let pos = self.c.pos();
        self.c.bump(); // '{'
        let start = self.c.i;
        let mut depth = 1;
        while let Some(ch) = self.c.bump() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        let body = &self.c.src[start..self.c.i - 1];
                        if body.trim().is_empty() {
                            self.error(pos, format!("empty binding in '{name}'; write {name}={{expression}}"));
                            return None;
                        }
                        return Some(body.to_string());
                    }
                }
                '"' | '\'' | '`' => {
                    let q = ch;
                    loop {
                        match self.c.bump() {
                            None => {
                                self.error(pos, format!("unclosed string in binding '{name}'; add {q}"));
                                return None;
                            }
                            Some('\\') => {
                                self.c.bump();
                            }
                            Some(c) if c == q => break,
                            Some(_) => {}
                        }
                    }
                }
                _ => {}
            }
        }
        self.error(pos, format!("unclosed binding in '{name}'; add '}}'"));
        None
    }

    fn close_tag(&mut self) {
        let pos = self.c.pos();
        self.c.eat("</");
        if !self.c.peek().is_some_and(is_name_start) {
            self.error(pos, "expected a tag name after '</'");
            self.skip_past('>');
            return;
        }
        let tag = self.read_name();
        self.c.skip_ws();
        if !self.c.eat(">") {
            self.error(self.c.pos(), format!("expected '>' to end </{tag}>; closing tags take no attributes"));
            self.skip_past('>');
        }
        self.flush_text(false);
        // HTML: an end tag of a void element (`<img></img>`, `</br>`) has
        // nothing to close, and a browser skips it
        if self.html && is_void(&tag) && self.stack.last().is_none_or(|o| o.tag != tag) {
            return;
        }
        let Some(top) = self.stack.last() else {
            self.error(pos, format!("unexpected </{tag}>: no element is open; remove it"));
            return;
        };
        if top.tag == tag {
            let node = top.node;
            self.stack.pop();
            self.end_node(node);
            return;
        }
        self.error(
            pos,
            format!("expected </{}> (opened at {}:{}), found </{tag}>", top.tag, top.pos.line, top.pos.col),
        );
        // Recover: if an outer element has this tag, close everything up to it.
        if let Some(k) = self.stack.iter().rposition(|o| o.tag == tag) {
            let inner: Vec<Open> = self.stack.drain(k..).collect();
            for o in &inner[1..inner.len() - 1] {
                self.error(
                    o.pos,
                    format!("unclosed <{t}> opened at {}:{}; add </{t}>", o.pos.line, o.pos.col, t = o.tag),
                );
            }
        }
    }

    /// Rule 3 of the whitespace rule for HTML: see [`finish_flow`]. With
    /// `ParseOptions::defer_flow` the edges of the elements that are no
    /// HTML elements wait.
    fn collapse_flow(&mut self) {
        let defer = self.defer_flow;
        self.doc.deferred = collapse(&mut self.doc, &|tag| defer && !is_html_block(tag));
    }

    /// Rule 3 of the whitespace rule: trim text at the edges of each parent.
    fn trim_edges(&mut self) {
        for &(idx, lead, trail) in &self.text_edges {
            let node = &self.doc.nodes[idx];
            let siblings = node.parent.map_or(&self.doc.roots, |p| &self.doc.nodes[p].children);
            let is_first = siblings.first() == Some(&idx);
            let is_last = siblings.last() == Some(&idx);
            let NodeKind::Text(t) = &mut self.doc.nodes[idx].kind else { continue };
            if is_last && trail {
                t.pop();
            }
            if is_first && lead {
                t.remove(0);
            }
        }
    }
}

/// The spaces of the texts of an HTML document collapse along the flow
/// of the text, as in CSS (`white-space: normal`). A text's collapsed
/// space at its start goes when the flow before it ends with one or
/// starts a line; a space at its end goes when a line ends after it.
/// Inline elements (`span`, `b`, `a` ...) are part of the flow; a box in
/// the line (`img`, `button`, a field) is content; every other element is
/// a block, with lines of its own.
///
/// The parser does this. With [`ParseOptions::defer_flow`] it leaves the
/// edges of elements that are no HTML elements alone; call this when the
/// document is whole (the components with no node are in place): the
/// rest collapses then, with every element that is left a block.
/// `wait`: elements whose edges still wait (a component that is not in
/// place yet). Doing it again changes nothing.
pub fn finish_flow(doc: &mut Document, wait: &dyn Fn(&str) -> bool) {
    doc.deferred = collapse(doc, wait);
}

/// The blocks of HTML: their edges never wait (`ParseOptions::defer_flow`).
fn is_html_block(tag: &str) -> bool {
    const BLOCKS: &[&str] = &[
        "div", "p", "section", "article", "aside", "header", "footer", "main", "nav", "ul", "ol", "li", "h1", "h2", "h3", "h4", "h5", "h6", "form",
        "fieldset", "legend", "blockquote", "pre", "figure", "figcaption", "details", "summary", "dl", "dt", "dd", "hr", "address", "body", "html",
        "dialog", "menu", "table", "thead", "tbody", "tfoot", "tr", "td", "th", "caption", "colgroup", "col", "hgroup", "search", "optgroup",
        "option", "picture",
    ];
    BLOCKS.contains(&tag.to_ascii_lowercase().as_str())
}

/// See [`finish_flow`]. Returns whether an element waited.
fn collapse(doc: &mut Document, wait: &dyn Fn(&str) -> bool) -> bool {
    let mut flow = Flow { space: true, trailing: None };
    let mut waited = false;
    let roots = doc.roots.clone();
    for r in roots {
        flow_node(doc, r, wait, &mut flow, &mut waited);
    }
    flow.line_end(doc);
    // (a text that lost its only space is no node: the space between two
    // items or blocks that collapsed)
    let spaces: Vec<usize> = (0..doc.nodes.len()).filter(|&i| matches!(&doc.nodes[i].kind, NodeKind::Text(t) if t.is_empty())).collect();
    for i in spaces {
        match doc.nodes[i].parent {
            Some(p) => doc.nodes[p].children.retain(|&c| c != i),
            None => doc.roots.retain(|&c| c != i),
        }
    }
    waited
}

fn flow_node(doc: &mut Document, i: usize, wait: &dyn Fn(&str) -> bool, flow: &mut Flow, waited: &mut bool) {
    let edge = doc.nodes[i].edge;
    let kind = match &mut doc.nodes[i].kind {
        NodeKind::Text(t) => {
            // (one space between two elements: collapsible at both ends)
            let (lead, trail) = if edge & crate::EDGE_KNOWN != 0 { (edge & crate::EDGE_LEAD != 0, edge & crate::EDGE_TRAIL != 0) } else { (t == " ", t == " ") };
            if lead && flow.space && t.starts_with([' ', '\n']) {
                t.remove(0);
            }
            if !t.is_empty() {
                let ends = trail && t.ends_with([' ', '\n']);
                flow.space = ends;
                flow.trailing = ends.then_some(i);
            }
            return;
        }
        NodeKind::Element { tag, .. } => match tag.to_ascii_lowercase().as_str() {
            // (the content a use gives takes the place of a slot later)
            "slot" if wait("slot") => 7,
            "a" | "abbr" | "b" | "bdi" | "bdo" | "big" | "cite" | "code" | "data" | "del" | "dfn" | "em" | "font" | "i" | "ins" | "kbd" | "label" | "mark" | "q" | "s" | "samp" | "small" | "span" | "strong" | "sub" | "sup" | "time" | "tt" | "u" | "var" | "output" | "text" | "ruby" | "rt" | "rp" | "map" | "slot" => 0,
            "show" | "repeat" => 6,
            "br" => 1,
            "wbr" | "style" | "script" | "template" | "link" | "meta" | "title" | "head" | "base" | "noscript" | "area" | "track" | "source" | "datalist" => 2,
            "svg" | "select" | "button" => 3,
            "img" | "input" | "textarea" | "video" | "audio" | "canvas" | "iframe" | "progress" | "meter" | "math" | "object" | "embed" => 5,
            // (an element that is no HTML element can be a component
            // with no node: its content takes its place later)
            _ if wait(tag) => 7,
            _ => 4,
        },
    };
    let children = doc.nodes[i].children.clone();
    match kind {
        // inline: its texts are part of the flow. An empty one (not a
        // `<text>` or a `<slot>`) may be a box in the line (`display:
        // inline-block`, an icon drawn by its `::before`), which the markup
        // does not tell: the spaces around it stay, and the page collapses
        // them as it runs when it is no box (renderfi's frame.rs, gap 602)
        0 if children.is_empty() && !matches!(&doc.nodes[i].kind, NodeKind::Element { tag, .. } if tag.eq_ignore_ascii_case("text") || tag.eq_ignore_ascii_case("slot")) => {
            *flow = Flow { space: false, trailing: None };
        }
        0 => {
            for c in children {
                flow_node(doc, c, wait, flow, waited);
            }
        }
        // a line break: the line ends there
        1 => {
            flow.line_end(doc);
        }
        2 => {}
        // the content of a `<show>` (there or not) and the rows of a
        // `<repeat>` (any number of them): no space collapses across
        // their edges here, the page collapses them as it runs. And an
        // element that waits: its edges are left as they are.
        6 | 7 => {
            *waited |= kind == 7;
            let mut inside = Flow { space: false, trailing: None };
            for c in children {
                flow_node(doc, c, wait, &mut inside, waited);
            }
            *flow = Flow { space: false, trailing: None };
        }
        // a box in the line: content of the line; inside it, lines of
        // its own (a field, a picture: content written as it is)
        3 | 5 => {
            if kind == 3 {
                let mut inside = Flow { space: true, trailing: None };
                for c in children {
                    flow_node(doc, c, wait, &mut inside, waited);
                }
                inside.line_end(doc);
            }
            *flow = Flow { space: false, trailing: None };
        }
        // a block: lines of its own, and the line before it ends
        _ => {
            flow.line_end(doc);
            for c in children {
                flow_node(doc, c, wait, flow, waited);
            }
            flow.line_end(doc);
        }
    }
}

/// The void elements of HTML: they never have content, so they need no
/// `/>`, and an end tag of one is skipped.
fn is_void(tag: &str) -> bool {
    matches!(tag, "br" | "img" | "input" | "hr" | "meta" | "wbr" | "source" | "track" | "col" | "area" | "embed" | "base" | "link")
}

/// Where the flow of the text is (see `Parser::collapse_flow`).
struct Flow {
    /// The flow ends with a collapsible space, or a line starts here.
    space: bool,
    /// The text whose collapsible space ends the flow.
    trailing: Option<usize>,
}

impl Flow {
    /// A line ends: the space at its end goes.
    fn line_end(&mut self, doc: &mut Document) {
        if let Some(i) = self.trailing.take()
            && let NodeKind::Text(t) = &mut doc.nodes[i].kind
            && t.ends_with([' ', '\n'])
        {
            t.pop();
        }
        self.space = true;
    }
}

/// Does every `{` of a text with bindings have its `}`? Braces inside
/// quoted texts of an expression do not count.
fn balanced(text: &str) -> bool {
    let (mut depth, mut quote) = (0u32, None);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(_), '\\') => {
                chars.next();
            }
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') if depth > 0 => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth == 0 && quote.is_none()
}
