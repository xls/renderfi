//! rf-markup: the renderfi markup language (an HTML subset) and CSS.
//!
//! Zero dependencies and independent of rf-core: this crate parses text into
//! plain data and matches selectors through the [`Element`] trait. renderfi
//! maps elements to reflected node types and declarations to properties.
//!
//! Markup:
//! ```html
//! <box id="root" class="panel dark" style="padding: 8">
//!   <style> .panel > text { color: var(--rf-fg, #ddd) } </style>
//!   <text>Hello &amp; welcome</text>
//!   Loose text becomes an anonymous text node.
//!   <viewport-3d camera="persp" on-click="select" items={scene.nodes} />
//! </box>
//! ```
//! Tag names are node type names (any `[a-z][a-z0-9-]*`); attribute names are
//! property names. There is no scripting, ever.

use std::collections::HashMap;
use std::fmt;

mod atrule;
mod cascade;
mod content;
mod counter_style;
mod counters;
mod css;
mod cursor;
mod invalidation;
mod markup;
pub use markup::finish_flow;
mod media;
mod selector;
mod serialize;
mod shorthand;

pub use serialize::{initial_value, seconds, serialize_shorthand};
pub use shorthand::{ANIMATION_ALL, ANIMATION_EXTRAS, ANIMATION_LONGHANDS, ANIMATION_RESET_DEFAULTS, ANIMATION_RESET_LONGHANDS, Expanded, TRANSITION_LONGHANDS, all_longhands, expand as expand_shorthand, family_longhands, family_shorthand, is_longhand_of, pending_parts, is_range_name, join_lists, reads_node, resolve_pending, shorthand_longhands};
pub use cascade::{SHAPE_PROPERTIES, VarReads, Won, has_var, is_box, is_logical_box};
pub use content::{Content, ContentEnv, ContentItem, ContentPart, CounterValues, content_text, content_text_with, content_uses_counters, content_uses_quotes, language_quotes, parse_content, parse_quotes, quote_step};
pub use counter_style::{CounterStyle, CounterStyles, CounterSystem};
pub use counters::{CounterOp, counter_text, marker_text, parse_counter_ops};

pub use media::{ColorScheme, Contrast, Media, Pointer, PointerDevices, ScrollFeature, ScrollQuery, ScrollState};

pub use invalidation::{AncestorFilter, Change, HasRule, Invalidation, Place, PlaceRule, SiblingRule, Targets};

pub use rf_util::{Material, MaterialQuery, Mode};

/// A range of bytes in a source text (a file, or the text given to a parse
/// function): `start..end`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Span {
        Span { start: start as u32, end: end as u32 }
    }

    pub fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }

    pub fn is_empty(self) -> bool {
        self.end <= self.start
    }
}

/// What a parse keeps besides the content.
#[derive(Clone, Copy, Debug, Default)]
pub struct ParseOptions {
    /// Keep the byte spans of elements, attributes, rules and declarations
    /// ([`Document::spans`], [`Stylesheet::spans`]). Tools that show
    /// "theme.css:42" or write changes back into files need them. Off by
    /// default: nothing is stored.
    pub spans: bool,
    /// Read the text as HTML where the two differ: `<br>`, `<img>`,
    /// `<input>`, `<hr>` and `<meta>` need no `/>`, and `<!DOCTYPE>` is
    /// skipped. A `<link rel="preset" href="html">` in the text turns this
    /// on for what follows it.
    pub html: bool,
    /// HTML only: `{...}` in text is a binding, as in renderfi markup
    /// (`<link rel="preset" href="html" bindings>` turns this on for what
    /// follows it). Without it a brace in the text of an HTML page is text.
    pub bindings: bool,
    /// Checks a value against the syntax of an `@property` rule. With it,
    /// an `initial-value` that does not fit the syntax is an error. This
    /// crate cannot read colors or lengths: the engine gives the check.
    pub values: Option<ValueCheck>,
    /// HTML only: leave the spaces at the edges of an element that is not
    /// an HTML element as they are, and note it ([`Document::deferred`]).
    /// Such an element can be a component with no node of its own, whose
    /// content takes its place: the spaces around it collapse by what
    /// that content is. The engine sets this, puts the components in
    /// place, and then calls [`finish_flow`].
    pub defer_flow: bool,
}

/// Does `value` fit `syntax`? Given by the engine (see
/// [`ParseOptions::values`] and [`StyleIndex::check_values`]).
pub type ValueCheck = fn(&Syntax, &str) -> bool;

/// Where one attribute is in the source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AttrSpan {
    /// From the name to the end of the value (the closing quote or brace).
    pub attr: Span,
    /// The value without its quotes or braces (empty for a flag).
    pub value: Span,
}

/// Where one markup node is in the source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodeSpan {
    /// The whole node: from `<` of the start tag to `>` of the end tag (or
    /// of `/>`); for text, the text run.
    pub node: Span,
    /// The start tag, `<` to `>`. Empty for text.
    pub open: Span,
    /// Index of the node's first attribute in [`DocSpans::attrs`].
    pub first_attr: u32,
}

/// The spans of a [`Document`], kept beside it ([`ParseOptions::spans`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocSpans {
    /// One per node of `Document::nodes`, same order. The bytes are those
    /// of the node's own file (`Document::file_of`).
    pub nodes: Vec<NodeSpan>,
    /// The attribute spans of all nodes, node after node, in the order of
    /// the node's `attrs`.
    pub attrs: Vec<AttrSpan>,
}

impl DocSpans {
    /// The spans of the attributes of node `idx`.
    pub fn attrs_of(&self, idx: usize) -> &[AttrSpan] {
        let Some(n) = self.nodes.get(idx) else { return &[] };
        let end = self.nodes.get(idx + 1).map_or(self.attrs.len(), |n| n.first_attr as usize);
        self.attrs.get(n.first_attr as usize..end).unwrap_or(&[])
    }
}

/// Where one declaration is in the source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeclSpan {
    /// From the name through the `;` (when there is one).
    pub decl: Span,
    /// The value, trimmed, without `!important`.
    pub value: Span,
}

/// Where one rule is in the source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RuleSpan {
    /// From the selectors through the closing `}`.
    pub rule: Span,
    /// The selector list, trimmed.
    pub selectors: Span,
    /// Between `{` and `}`.
    pub block: Span,
    /// Index of the rule's first declaration in [`SheetSpans::decls`].
    pub first_decl: u32,
}

/// The spans of a [`Stylesheet`], kept beside it ([`ParseOptions::spans`]),
/// and the files its rules came from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SheetSpans {
    /// One per rule of `Stylesheet::rules`, same order. The bytes are those
    /// of the rule's own file ([`SheetSpans::file_of`]).
    pub rules: Vec<RuleSpan>,
    /// The declaration spans of all rules, rule after rule.
    pub decls: Vec<DeclSpan>,
    /// Which file rules came from, when a sheet was put together from
    /// files: (first rule index, file path), sorted by index.
    pub files: Vec<(u32, String)>,
}

impl SheetSpans {
    /// The spans of the declarations of rule `idx`.
    pub fn decls_of(&self, idx: usize) -> &[DeclSpan] {
        let Some(r) = self.rules.get(idx) else { return &[] };
        let end = self.rules.get(idx + 1).map_or(self.decls.len(), |r| r.first_decl as usize);
        self.decls.get(r.first_decl as usize..end).unwrap_or(&[])
    }

    /// The file rule `idx` came from. `None`: no file (text given in code,
    /// a `<style>` block of markup given in code).
    pub fn file_of(&self, idx: usize) -> Option<&str> {
        let i = self.files.partition_point(|(start, _)| *start as usize <= idx);
        i.checked_sub(1).map(|i| self.files[i].1.as_str()).filter(|f| !f.is_empty())
    }
}

/// 1-based line and column of a source position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pos {
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub pos: Pos,
    /// Human and AI readable, with a suggestion when possible
    /// (e.g. "unclosed <box> opened at 3:5; add </box>").
    pub message: String,
}

impl fmt::Display for Pos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.col)
    }
}

/// Prints `line:col: message`.
impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.pos, self.message)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AttrValue {
    /// `name="value"` / `name='value'` (entities decoded).
    String(String),
    /// Bare `name` (boolean attribute).
    Flag,
    /// `name={expression}`: a data binding, stored verbatim (without braces).
    Binding(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    pub name: String,
    pub value: AttrValue,
    pub pos: Pos,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NodeKind {
    Element { tag: String, attrs: Vec<Attr> },
    /// Whitespace-collapsed text (runs of whitespace -> one space; text that
    /// is only whitespace between elements is dropped).
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarkupNode {
    pub kind: NodeKind,
    /// Indices into `Document::nodes`.
    pub children: Vec<usize>,
    pub parent: Option<usize>,
    pub pos: Pos,
    /// A text with bindings: `Hello {user.name}`. Its `{...}` pieces are
    /// expressions. A brace that is text (written `&#123;` or `&#125;`)
    /// is kept as a private character: [`plain_text`] gives the brace back.
    /// False for every other node, and then the text is as it shows.
    pub dynamic: bool,
    /// A text of an HTML document: which of its ends is a space that
    /// collapses ([`EDGE_KNOWN`], [`EDGE_LEAD`], [`EDGE_TRAIL`]). 0 for
    /// other nodes.
    pub edge: u8,
    /// The use of a component this node was copied for: an index into
    /// [`Document::sites`] plus 1. 0: none.
    pub site: u32,
}

/// [`MarkupNode::edge`]: the parser noted the ends of this text.
pub const EDGE_KNOWN: u8 = 1;
/// [`MarkupNode::edge`]: the text starts with a space that collapses.
pub const EDGE_LEAD: u8 = 2;
/// [`MarkupNode::edge`]: the text ends with a space that collapses.
pub const EDGE_TRAIL: u8 = 4;

/// A use of a component with no node of its own (`<avatar .../>`), whose
/// template was copied into the document in its place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Site {
    /// The component.
    pub name: std::sync::Arc<str>,
    /// The file of the use ("" when it is not known) and its place.
    pub file: std::sync::Arc<str>,
    pub pos: Pos,
    /// The use this one is inside of (a component used in a component).
    pub outer: Option<std::sync::Arc<Site>>,
}

/// The private characters that stand for `{` and `}` written as
/// character references, in a text with bindings.
const ESCAPED_OPEN: char = '\u{f87b}';
const ESCAPED_CLOSE: char = '\u{f87d}';

/// The private character for a brace that is text. None: not a brace.
pub(crate) fn escape_brace(ch: char) -> Option<char> {
    match ch {
        '{' => Some(ESCAPED_OPEN),
        '}' => Some(ESCAPED_CLOSE),
        _ => None,
    }
}

/// A piece of a text with bindings as it shows: the braces that were
/// written as character references are braces again.
pub fn plain_text(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains([ESCAPED_OPEN, ESCAPED_CLOSE]) {
        std::borrow::Cow::Owned(text.replace(ESCAPED_OPEN, "{").replace(ESCAPED_CLOSE, "}"))
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

/// Texts side by side under one parent become one text, as the parser
/// makes one text of them. (They are side by side when a document was
/// put together from parts: the text of a component's template and the
/// text a use gives for its slot.) A text with bindings and a plain one
/// make a text with bindings.
pub fn merge_texts(doc: &mut Document) {
    let escape = |t: &str| t.replace('{', &ESCAPED_OPEN.to_string()).replace('}', &ESCAPED_CLOSE.to_string());
    for p in 0..=doc.nodes.len() {
        let kids = if p == doc.nodes.len() { doc.roots.clone() } else { doc.nodes[p].children.clone() };
        if !kids.windows(2).any(|w| matches!((&doc.nodes[w[0]].kind, &doc.nodes[w[1]].kind), (NodeKind::Text(_), NodeKind::Text(_)))) {
            continue;
        }
        let mut out: Vec<usize> = Vec::with_capacity(kids.len());
        for k in kids {
            let prev = out.last().copied().filter(|&l| matches!(doc.nodes[l].kind, NodeKind::Text(_)));
            let (Some(l), NodeKind::Text(t)) = (prev, &doc.nodes[k].kind) else {
                out.push(k);
                continue;
            };
            let (text, dynamic, edge) = (t.clone(), doc.nodes[k].dynamic, doc.nodes[k].edge);
            let was = doc.nodes[l].dynamic;
            let NodeKind::Text(first) = &mut doc.nodes[l].kind else { continue };
            // (a brace of a plain text is text in the text with bindings too)
            match (was, dynamic) {
                (false, true) => *first = escape(first) + &text,
                (true, false) => first.push_str(&escape(&text)),
                _ => first.push_str(&text),
            }
            doc.nodes[l].dynamic = was || dynamic;
            doc.nodes[l].edge = (doc.nodes[l].edge & (EDGE_KNOWN | EDGE_LEAD)) | (edge & (EDGE_KNOWN | EDGE_TRAIL));
            doc.nodes[k].parent = None;
        }
        if p == doc.nodes.len() {
            doc.roots = out;
        } else {
            doc.nodes[p].children = out;
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    /// Arena; parents come before their children.
    pub nodes: Vec<MarkupNode>,
    /// Top-level nodes.
    pub roots: Vec<usize>,
    /// Contents of every `<style>` element and every `<link rel="stylesheet">`
    /// (as a sheet with one import), in document order (not in `nodes`).
    pub stylesheets: Vec<Stylesheet>,
    /// Which file nodes came from, when files were put together (`<include>`):
    /// (first node index, file path), sorted by index. Empty for one source.
    pub files: Vec<(usize, String)>,
    /// Byte spans of the nodes and attributes ([`ParseOptions::spans`]).
    pub spans: Option<Box<DocSpans>>,
    /// `<style scoped>` blocks: (index in `stylesheets`, the `<component>`
    /// element it is in). Only a component's own nodes take these rules.
    pub scoped: Vec<(usize, usize)>,
    /// `<link rel="component" href="...">` elements, in document order.
    pub component_links: Vec<ComponentLink>,
    /// `<link rel="preset" href="html">`: the document uses the HTML
    /// element names. The engine turns its HTML preset on.
    pub html: bool,
    /// `<link rel="preset" href="html" bindings>`: braces in the text of
    /// the HTML page are bindings ([`ParseOptions::bindings`]).
    pub bindings: bool,
    /// `<script>` elements, in document order (not in `nodes`). The parser
    /// runs nothing; a script host of the app does (the engine's `script`
    /// module).
    pub scripts: Vec<ScriptBlock>,
    /// Problems that do not stop the load (an HTML page's `<link
    /// rel="icon">`): the engine passes them on as warnings.
    pub warnings: Vec<Diagnostic>,
    /// The uses of components whose templates were copied into this
    /// document ([`MarkupNode::site`]).
    pub sites: Vec<std::sync::Arc<Site>>,
    /// HTML: spaces at the edges of some elements wait for
    /// [`finish_flow`] ([`ParseOptions::defer_flow`]).
    pub deferred: bool,
    /// `<link rel="components" href="parts/"/>`: folders where a tag that
    /// is no type is looked up as `<folder>/<tag>.rfml`.
    pub component_dirs: Vec<(String, Pos)>,
    /// The document is a part of another one ([`Document::subtrees`]): it
    /// holds the nodes of a template and nothing else.
    pub part: bool,
}

/// `<script type="text/angelscript">...</script>` or `<script type="..."
/// src="file"/>`: a script section as written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptBlock {
    /// The `type` attribute in lower case (a MIME type); empty when there
    /// is none.
    pub mime: String,
    /// The `src` attribute: the file that holds the text.
    pub src: Option<String>,
    /// The text between the tags, as written (nothing is trimmed, so that
    /// line numbers of the script are lines of the file from `pos` on).
    pub text: String,
    /// Where `text` starts in the file.
    pub pos: Pos,
    /// Where the `<script>` tag starts.
    pub tag_pos: Pos,
    /// The `<component>` element it is in (an index into `nodes`), or None
    /// for a script of the document.
    pub component: Option<usize>,
    /// The bytes of `text` in the file.
    pub span: Span,
    /// When it runs: `defer` and `async`, with the web's meaning.
    pub timing: ScriptTiming,
}

/// When a script section runs, in the words of the web.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScriptTiming {
    /// A plain `<script>`: it is built and started before the markup
    /// around it is built.
    #[default]
    Now,
    /// `<script defer>`: it is built in the background while the markup
    /// shows. It starts when it is built and the markup is built, in the
    /// order of the document.
    Defer,
    /// `<script async>`: it is built in the background and starts as soon
    /// as it is built, in any order.
    Async,
}

/// `<link rel="component" href="card.rfml"/>`: a file of components to load.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComponentLink {
    pub href: String,
    /// `name="card"`: the component the file defines, so markup can use it
    /// before a file from the network arrives. Default: the file name
    /// without its extension (`card` for `ui/card.rfml`).
    pub name: Option<String>,
    pub pos: Pos,
}

impl ComponentLink {
    /// The component name: `name`, else the file name without its extension.
    pub fn component_name(&self) -> String {
        if let Some(n) = &self.name {
            return n.clone();
        }
        let file = self.href.rsplit('/').next().unwrap_or(&self.href);
        let file = file.split(['?', '#']).next().unwrap_or(file);
        file.split('.').next().unwrap_or(file).to_ascii_lowercase()
    }
}

impl MarkupNode {
    /// The tag name, for elements.
    pub fn tag(&self) -> Option<&str> {
        match &self.kind {
            NodeKind::Element { tag, .. } => Some(tag),
            NodeKind::Text(_) => None,
        }
    }

    /// An attribute's value, for elements.
    pub fn attr(&self, name: &str) -> Option<&AttrValue> {
        match &self.kind {
            NodeKind::Element { attrs, .. } => attrs.iter().find(|a| a.name == name).map(|a| &a.value),
            NodeKind::Text(_) => None,
        }
    }

    /// The text, for text nodes.
    pub fn text(&self) -> Option<&str> {
        match &self.kind {
            NodeKind::Text(t) => Some(t),
            NodeKind::Element { .. } => None,
        }
    }
}

impl Document {
    /// The file node `idx` came from (see `files`).
    pub fn file_of(&self, idx: usize) -> Option<&str> {
        let i = self.files.partition_point(|(start, _)| *start <= idx);
        i.checked_sub(1).map(|i| self.files[i].1.as_str()).filter(|f| !f.is_empty())
    }

    /// The element children of node `idx` (text nodes skipped).
    pub fn element_children(&self, idx: usize) -> impl Iterator<Item = usize> + '_ {
        self.nodes[idx].children.iter().copied().filter(|&c| self.nodes[c].tag().is_some())
    }

    /// A small document with only the nodes `tops` and what is below them,
    /// and the places of `tops` in it. For a template that is kept while
    /// the document it came from is not (the rows of a list). The new
    /// document has the nodes (in the same order, with their positions
    /// and files) and `html`; it has no sheets, scripts or spans, and the
    /// nodes of `tops` have no parent. It is marked as a part (`part`).
    pub fn subtrees(&self, tops: &[usize]) -> (Document, Vec<usize>) {
        let mut kept: Vec<usize> = Vec::new();
        let mut stack: Vec<usize> = tops.to_vec();
        while let Some(i) = stack.pop() {
            kept.push(i);
            stack.extend(&self.nodes[i].children);
        }
        kept.sort_unstable();
        kept.dedup();
        // (the kept nodes are sorted: the new index is the place in the list)
        let place = |old: usize| kept.binary_search(&old).expect("a kept node");
        let mut out = Document { html: self.html, sites: self.sites.clone(), deferred: self.deferred, part: true, ..Document::default() };
        let mut file = None;
        for (new, &old) in kept.iter().enumerate() {
            let n = &self.nodes[old];
            let parent = n.parent.and_then(|p| kept.binary_search(&p).ok()).filter(|_| !tops.contains(&old));
            out.nodes.push(MarkupNode { kind: n.kind.clone(), children: n.children.iter().map(|&c| place(c)).collect(), parent, pos: n.pos, dynamic: n.dynamic, edge: n.edge, site: n.site });
            let from = self.files.partition_point(|(start, _)| *start <= old).checked_sub(1);
            if from != file {
                file = from;
                out.files.extend(from.map(|f| (new, self.files[f].1.clone())));
            }
        }
        let tops: Vec<usize> = tops.iter().map(|&t| place(t)).collect();
        out.roots = tops.clone();
        (out, tops)
    }
}

#[cfg(test)]
mod subtree_tests {
    use super::*;

    /// The small document of a template has the same nodes as the part of
    /// the big one, under new numbers, with their files.
    #[test]
    fn subtrees_keep_the_nodes_their_order_and_their_files() {
        let mut doc = parse_document("<box><text>a</text><repeat><box id='row'><text>b</text><text>c</text></box>loose<box/></repeat><text>z</text></box>").unwrap();
        let repeat = (0..doc.nodes.len()).find(|&i| doc.nodes[i].tag() == Some("repeat")).unwrap();
        let first = doc.nodes[repeat].children[0];
        doc.files = vec![(0, "a.rfml".into()), (first + 1, "b.rfml".into()), (repeat + 100, "c.rfml".into())];
        let tops = doc.nodes[repeat].children.clone();
        let (small, new_tops) = doc.subtrees(&tops);
        assert_eq!(new_tops.len(), tops.len());
        assert!(small.nodes.len() < doc.nodes.len());
        assert!(small.stylesheets.is_empty() && small.spans.is_none());
        // the same tree below each top, with the same files
        fn same(a: &Document, i: usize, b: &Document, k: usize, top: bool) -> usize {
            let (x, y) = (&a.nodes[i], &b.nodes[k]);
            assert_eq!((&x.kind, x.pos, x.dynamic), (&y.kind, y.pos, y.dynamic));
            assert_eq!(a.file_of(i), b.file_of(k), "node {i}");
            assert_eq!(x.children.len(), y.children.len());
            if top {
                assert_eq!(y.parent, None);
            }
            let mut count = 1;
            for (&c, &d) in x.children.iter().zip(&y.children) {
                assert_eq!(b.nodes[d].parent, Some(k));
                count += same(a, c, b, d, false);
            }
            count
        }
        let mut count = 0;
        for (&old, &new) in tops.iter().zip(&new_tops) {
            count += same(&doc, old, &small, new, true);
        }
        assert_eq!(count, small.nodes.len(), "nothing else is in the small document");
        assert_eq!(small.file_of(new_tops[0]), Some("a.rfml"));
    }
}

/// Parse markup. Recovers from errors to report as many as possible (at most
/// 50); returns `Err` when there is at least one error. `<style>` contents are
/// parsed as CSS. See the `markup` module docs for the whitespace rule:
/// whitespace runs become one space, whitespace-only text is dropped, and
/// text at the start/end of a parent is trimmed.
pub fn parse_document(src: &str) -> Result<Document, Vec<Diagnostic>> {
    markup::parse(src, ParseOptions::default(), &ParseLimits::default())
}

/// Elements nested deeper than this are an error in every document: code
/// that walks the tree (building, layout, hit tests) uses the call stack,
/// and a small file of `<box><box><box>...` must not be able to end the
/// process.
pub const MAX_DEPTH: usize = 256;

/// Limits for markup that is not trusted (see [`parse_document_with`]).
/// The parser stops with an error at the first limit that is passed, so a
/// hostile file costs no more than the limits allow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseLimits {
    /// Most nodes (elements and texts).
    pub nodes: usize,
    /// Deepest nesting of elements (never more than [`MAX_DEPTH`]).
    pub depth: usize,
    /// Most bytes of CSS in all `<style>` elements together.
    pub style_bytes: usize,
}

impl Default for ParseLimits {
    /// No limits but [`MAX_DEPTH`].
    fn default() -> Self {
        ParseLimits { nodes: usize::MAX, depth: MAX_DEPTH, style_bytes: usize::MAX }
    }
}

/// [`parse_document`] with options (byte spans).
pub fn parse_document_with(src: &str, options: ParseOptions) -> Result<Document, Vec<Diagnostic>> {
    markup::parse(src, options, &ParseLimits::default())
}

/// Like [`parse_document_with`], with limits that hold while parsing.
pub fn parse_document_limited(src: &str, options: ParseOptions, limits: &ParseLimits) -> Result<Document, Vec<Diagnostic>> {
    markup::parse(src, options, limits)
}

// ---- CSS ---------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    /// Lowercase property name; custom properties keep their `--` prefix.
    /// Shorthands are already split into their longhands (`flex: 1` is
    /// three declarations), except `margin`, `padding`, `gap` and
    /// `overflow`, which are properties of their own (the rule index
    /// splits them when a sheet uses their longhands).
    pub name: String,
    /// Raw value text, trimmed, `!important` removed. May contain `var(...)`.
    pub value: String,
    pub important: bool,
    pub pos: Pos,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combinator {
    /// `a b`
    Descendant,
    /// `a > b`
    Child,
    /// `a + b`: `b` comes right after `a` under the same parent.
    NextSibling,
    /// `a ~ b`: `b` comes somewhere after `a` under the same parent.
    SubsequentSibling,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PseudoClass {
    Hover,
    Active,
    Focus,
    Disabled,
    Checked,
    /// `:drop-target`: a drag from another app or window is over the node, and it takes the drop.
    DropTarget,
    /// `:dragging`: the node is being dragged (a pan, an `on-drag` drag, or a
    /// drag of a `draggable` node), or is a sortable item that is lifted.
    Dragging,
    /// `:valid`, `:invalid`, `:user-invalid`: the `validity` property (form validation).
    Valid,
    Invalid,
    UserInvalid,
    FirstChild,
    LastChild,
    /// `:root`: an element with no parent.
    Root,
    /// `:loading`: an image, svg or include waiting for its file.
    Loading,
    /// `:broken`: an image or svg whose file could not be loaded.
    Broken,
    /// `:focus-within`: the node or a node inside it has the focus.
    FocusWithin,
    /// `:focus-visible`: the node has the focus and should show it (the
    /// focus came from the keyboard, or the node takes text).
    FocusVisible,
    /// `:placeholder-shown`: a text field that is empty.
    PlaceholderShown,
    /// `:enabled`: not `:disabled`.
    Enabled,
    /// `:read-write`: a text field the user can change (not `readonly`,
    /// not `disabled`).
    ReadWrite,
    /// `:read-only`: not `:read-write`.
    ReadOnly,
    /// `:only-child`
    OnlyChild,
    /// `:first-of-type`, `:last-of-type`, `:only-of-type`
    FirstOfType,
    LastOfType,
    OnlyOfType,
    /// `:empty`: no children.
    Empty,
    /// `:nth-child()`, `:nth-last-child()`, `:nth-of-type()`, `:nth-last-of-type()`
    Nth(Box<Nth>),
    /// `:not(a, b)`: none of the selectors match.
    Not(Vec<Selector>),
    /// `:is(a, b)`: one of the selectors matches.
    Is(Vec<Selector>),
    /// `:where(a, b)`: like `:is`, with no specificity.
    Where(Vec<Selector>),
    /// `:has(> a, + b, c)`: one of the relative selectors finds a node
    /// (below the element, or after it for `+` and `~`).
    Has(Vec<Relative>),
    /// `:dir(rtl)` (true) or `:dir(ltr)`: the `dir` attribute of the
    /// element or the nearest element above it with one (ltr without one).
    Dir(bool),
    /// `:lang(en, fr-CA)`: the `lang` attribute of the element or the
    /// nearest element above it with one is one of these, or starts with
    /// one and `-` (any case).
    Lang(Vec<String>),
    /// `:link`, `:any-link`: an element with an `href`.
    AnyLink,
    /// `:visited`: never (an app has no history of visits).
    Visited,
    /// `:target`: the node the app named as the target (`Ui::set_target`).
    Target,
    /// `:exiting`: the node was removed with `Ui::remove` and stays shown
    /// until its exit transitions and animations end (renderfi only).
    Exiting,
    /// The rules of an `@starting-style` block: the parser adds it to the
    /// last compound of their selectors. It matches only while the engine
    /// makes the starting style of a node that appears. It has no name in
    /// CSS.
    Starting,
    /// The pseudo-classes of form controls and of the top layer
    /// (`:required`, `:modal`, ...): one of the bits of [`state::FORM`],
    /// read with [`Element::form_state`]. [`FORM_PSEUDO`] has their names.
    Form(u32),
    /// `:state(name)`: a custom state of the element: a word of its
    /// `states` attribute (`Ui::set_custom_state` sets it).
    State(String),
    /// The lower limit of `@scope (root) to (limit)`: the parser adds it
    /// to the last compound of the rules in the block. It holds when,
    /// going up from the element, a root comes before a limit. It has no
    /// name in CSS.
    InScope(Box<ScopeLimit>),
}

/// The selectors of `@scope (root) to (limit)` (see [`PseudoClass::InScope`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeLimit {
    pub root: Vec<Selector>,
    pub limit: Vec<Selector>,
}

/// The names of the [`PseudoClass::Form`] pseudo-classes and their bits.
pub const FORM_PSEUDO: [(&str, u32); 13] = [
    ("required", state::REQUIRED),
    ("optional", state::OPTIONAL),
    ("indeterminate", state::INDETERMINATE),
    ("in-range", state::IN_RANGE),
    ("out-of-range", state::OUT_OF_RANGE),
    ("default", state::DEFAULT),
    ("user-valid", state::USER_VALID),
    ("popover-open", state::POPOVER_OPEN),
    ("modal", state::MODAL),
    ("fullscreen", state::FULLSCREEN),
    ("open", state::OPEN),
    ("autofill", state::AUTOFILL),
    ("glass-dark", state::GLASS_DARK),
];

/// The argument of `:nth-child(2n+1 of .x)` and its relatives: the
/// element is number `a*n + b` (n = 0, 1, ...) counting from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nth {
    pub a: i32,
    pub b: i32,
    /// Count from the last sibling (`:nth-last-*`).
    pub last: bool,
    /// Count only the siblings of the element's type (`:nth-of-type`).
    pub of_type: bool,
    /// `of S`: count only the siblings one of these selectors matches
    /// (the element itself must match too).
    pub of: Option<Vec<Selector>>,
}

/// One argument of `:has()`: how the first compound of `selector` stands
/// to the element (`:has(> a)` is `Child`; no combinator is `Descendant`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relative {
    pub first: Combinator,
    pub selector: Selector,
}

/// How an attribute selector compares the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttrOp {
    /// `[a=v]`
    Equals,
    /// `[a^=v]`: starts with
    Prefix,
    /// `[a$=v]`: ends with
    Suffix,
    /// `[a*=v]`: has it somewhere
    Substring,
    /// `[a~=v]`: one of the words (space separated)
    Word,
    /// `[a|=v]`: `v`, or starts with `v-`
    Dash,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttrMatch {
    /// `[name]`
    Exists(String),
    /// `[name=value]`
    Equals(String, String),
    /// The other forms: `[name^=value]`, `[name$=value]`, `[name*=value]`,
    /// `[name~=value]`, `[name|=value]`, and any of them with the `i` flag
    /// (the last field: ASCII letters match in any case).
    Op(String, AttrOp, String, bool),
}

impl AttrMatch {
    /// The attribute's name.
    pub fn name(&self) -> &str {
        match self {
            AttrMatch::Exists(n) | AttrMatch::Equals(n, _) | AttrMatch::Op(n, ..) => n,
        }
    }
}

/// One compound selector, e.g. `box.panel#main:hover[open]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compound {
    /// `None` = `*` or omitted.
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub pseudo: Vec<PseudoClass>,
    pub attrs: Vec<AttrMatch>,
    /// `:host` or `:host(...)`: in a component's scoped style, the
    /// component node itself (the other conditions are those of the
    /// argument). Matches nothing in other sheets.
    pub host: bool,
    /// `::part(name)`: a node inside a component that has `part="name"`.
    /// The rest of the compound must match the component node.
    pub part: Option<String>,
    /// `::before` or `::after`: the generated node of an element. The rest
    /// of the compound must match that element (the node's parent).
    pub generated: Option<Generated>,
    /// The tag names a node type only: it does not match an element by its
    /// [`Element::tag_alias`]. The parser never sets it; a [`StyleIndex`]
    /// sets it on the rules of the sheets that name types only (a skin's
    /// `input` is the text field, not the date picker of an `<input
    /// type="date">`), see [`StyleIndex::set_types_only`].
    pub types_only: bool,
}

/// The pseudo-elements. `::before` and `::after` are generated nodes: the
/// engine makes each as a real child node whose tag is [`Generated::tag`];
/// a `::before` rule matches that child when the rest of the selector
/// matches its parent. `::marker` is the same for the marker child of a
/// list item (`li-marker`, which the HTML preset makes). `::selection`
/// never reaches the index: the sheet's rules for it become rules for the
/// element itself, with `selection-color` and `selection-background-color`.
/// `::backdrop` is
/// the `backdrop` node around an element in the top layer (a modal
/// dialog): it matches that node when the rest of the selector matches its
/// first child. `::first-line`, `::first-letter` and `::placeholder` make
/// no node and never reach the buckets: the engine asks for their
/// declarations per element ([`StyleIndex::text_pseudo_matched`]) and
/// applies them to the first line or the first letter of the element's
/// text, or to the placeholder text of a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generated {
    Before,
    After,
    Marker,
    Placeholder,
    Selection,
    Backdrop,
    FirstLine,
    FirstLetter,
    /// `::-webkit-scrollbar` and its parts: like `::selection`, their
    /// rules become rules for the scroll container itself, with the
    /// scroll bar variables (`--rf-scrollbar-size`, `--rf-scrollbar-color` ...)
    /// and `scrollbar-width`.
    Scrollbar,
    ScrollbarThumb,
    /// `::-webkit-scrollbar-thumb:hover`.
    ScrollbarThumbHover,
    /// `::-webkit-scrollbar-thumb:active`.
    ScrollbarThumbActive,
    ScrollbarTrack,
    /// `::-webkit-scrollbar-corner`, `-button`, `-track-piece`,
    /// `::-webkit-resizer`: renderfi's bars have none of these parts.
    ScrollbarOther,
}

impl Generated {
    /// `::-webkit-scrollbar` or one of its parts.
    pub fn is_scrollbar(self) -> bool {
        matches!(self, Generated::Scrollbar | Generated::ScrollbarThumb | Generated::ScrollbarThumbHover | Generated::ScrollbarThumbActive | Generated::ScrollbarTrack | Generated::ScrollbarOther)
    }

    /// The tag of the generated node: `pseudo-before` or `pseudo-after`.
    pub fn tag(self) -> &'static str {
        match self {
            Generated::Before => "pseudo-before",
            Generated::After => "pseudo-after",
            Generated::Marker => "li-marker",
            Generated::Backdrop => "backdrop",
            Generated::Placeholder | Generated::Selection | Generated::FirstLine | Generated::FirstLetter => "",
            Generated::Scrollbar | Generated::ScrollbarThumb | Generated::ScrollbarThumbHover | Generated::ScrollbarThumbActive | Generated::ScrollbarTrack | Generated::ScrollbarOther => "",
        }
    }

    /// `::first-line`, `::first-letter` or `::placeholder`: a part of the
    /// text of the element the rest of the selector matches. Its rules
    /// style that element's text (or the placeholder it shows); no node is
    /// made.
    pub fn is_text_part(self) -> bool {
        matches!(self, Generated::FirstLine | Generated::FirstLetter | Generated::Placeholder)
    }

    /// `::before` or `::after`: a node the engine makes for the `content`.
    pub fn makes_node(self) -> bool {
        matches!(self, Generated::Before | Generated::After)
    }
}

impl Compound {
    /// Call `f` for this compound and every compound inside its `:not()`,
    /// `:is()`, `:where()`, `:has()` and `:nth-child(... of S)` arguments.
    pub fn visit<'a>(&'a self, f: &mut dyn FnMut(&'a Compound)) {
        f(self);
        for p in &self.pseudo {
            match p {
                PseudoClass::Not(list) | PseudoClass::Is(list) | PseudoClass::Where(list) => list.iter().for_each(|s| s.visit(f)),
                PseudoClass::Has(list) => list.iter().for_each(|r| r.selector.visit(f)),
                PseudoClass::Nth(n) => n.of.iter().flatten().for_each(|s| s.visit(f)),
                PseudoClass::InScope(s) => s.root.iter().chain(&s.limit).for_each(|s| s.visit(f)),
                _ => {}
            }
        }
    }
}

impl Compound {
    /// Mark this compound and the ones inside its pseudo-classes as
    /// naming node types only (see [`Compound::types_only`]).
    fn set_types_only(&mut self) {
        self.types_only = true;
        for p in &mut self.pseudo {
            match p {
                PseudoClass::Not(list) | PseudoClass::Is(list) | PseudoClass::Where(list) => list.iter_mut().for_each(Selector::set_types_only),
                PseudoClass::Has(list) => list.iter_mut().for_each(|r| r.selector.set_types_only()),
                PseudoClass::Nth(n) => n.of.iter_mut().flatten().for_each(Selector::set_types_only),
                PseudoClass::InScope(s) => s.root.iter_mut().chain(&mut s.limit).for_each(Selector::set_types_only),
                _ => {}
            }
        }
    }
}

impl Selector {
    /// Call `f` for every compound of the selector, also the ones inside
    /// the arguments of pseudo-classes.
    pub fn visit<'a>(&'a self, f: &mut dyn FnMut(&'a Compound)) {
        self.parts.iter().for_each(|c| c.visit(f));
    }

    /// Does the selector match `el`? For tools (renderfi's part report);
    /// the limits of an `@scope` block are not looked at.
    pub fn matches<E: Element>(&self, el: E) -> bool {
        selector::matches(self, el, None)
    }

    /// Mark every compound as naming node types only (see
    /// [`Compound::types_only`]).
    pub(crate) fn set_types_only(&mut self) {
        self.parts.iter_mut().for_each(Compound::set_types_only);
    }
}

/// Whether an element with a name is anywhere (see
/// [`StyleIndex::shape_declarations`]).
pub type MayHave<'a> = &'a dyn Fn(Name, &str) -> bool;

/// The hash of a name for [`Element::document_may_have_hash`] (FNV-1a
/// over the kind and the name; tags in any case hash the same).
pub fn name_hash(kind: Name, name: &str) -> u32 {
    let tag = kind == Name::Tag;
    let mut h: u32 = 0x811c_9dc5 ^ kind as u32;
    h = h.wrapping_mul(0x0100_0193);
    for &b in name.as_bytes() {
        let b = if tag { b.to_ascii_lowercase() } else { b };
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    h
}

/// What a name is the name of ([`Element::document_may_have`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Name {
    /// Tags match in any case.
    Tag,
    Id,
    Class,
    /// The name of an attribute that is set (`[open]`, `[data-x="1"]`).
    Attr,
}

/// A complex selector. `parts[0]` is the leftmost compound; `combinators[i]`
/// joins `parts[i]` and `parts[i + 1]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selector {
    pub parts: Vec<Compound>,
    pub combinators: Vec<Combinator>,
    /// (ids, classes + attributes + pseudo-classes, tags), CSS specificity.
    pub specificity: (u16, u16, u16),
}

/// `@media (min-width: 600px) and (max-width: 1200px)`; `None` bounds are open.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MediaQuery {
    pub min_width: Option<f32>,
    pub max_width: Option<f32>,
    pub min_height: Option<f32>,
    pub max_height: Option<f32>,
    /// `(renderfi-mode: release|debug|editor)`: the rules hold only when
    /// the app's mode fits ([`Mode::fits`]). The viewport does not matter
    /// for it: [`StyleIndex::for_mode`] leaves the other rules out.
    pub mode: Option<Mode>,
    /// `(window-material: none|blur|mica|acrylic|vibrancy|any)`: the rules
    /// hold only when the window shows that material of the OS
    /// ([`MediaEnv::material`]). Like `mode`, the index leaves the other
    /// rules out.
    pub material: Option<MaterialQuery>,
    /// `(prefers-reduced-motion: reduce)` is `Some(true)`,
    /// `(prefers-reduced-motion: no-preference)` is `Some(false)`: the rules
    /// hold only when the user's setting is the same
    /// ([`MediaEnv::reduced_motion`]). Like `mode`, the index leaves the
    /// other rules out.
    pub reduced_motion: Option<bool>,
    /// `(prefers-reduced-transparency: reduce)` is `Some(true)`,
    /// `no-preference` `Some(false)` ([`MediaEnv::reduced_transparency`]).
    pub reduced_transparency: Option<bool>,
    /// `(window-focus: inactive)` is `Some(true)`, `(window-focus:
    /// active)` `Some(false)` ([`MediaEnv::window_inactive`]). Not CSS of
    /// the web: renderfi's.
    pub window_inactive: Option<bool>,
    /// `(orientation: landscape)` is `Some(true)` (width at least the height).
    pub orientation: Option<bool>,
    /// `aspect-ratio` bounds (width / height).
    pub min_aspect: Option<f32>,
    pub max_aspect: Option<f32>,
    /// `(prefers-color-scheme: ...)` ([`MediaEnv::color_scheme`]).
    pub color_scheme: Option<ColorScheme>,
    /// `(prefers-contrast: ...)` ([`MediaEnv::contrast`]).
    pub contrast: Option<Contrast>,
    /// `(hover: hover)` is `Some(true)`, `(hover: none)` `Some(false)`
    /// ([`PointerDevices::hover`]).
    pub hover: Option<bool>,
    /// `(pointer: ...)` ([`PointerDevices::pointer`]).
    pub pointer: Option<Pointer>,
    /// `(any-hover: hover)` is `Some(true)`, `(any-hover: none)` `Some(false)`.
    pub any_hover: Option<bool>,
    /// `(any-pointer: ...)`: the kinds some pointer must be, as bits of
    /// [`PointerDevices::bit`] (0: not asked). `(any-pointer: fine) and
    /// (any-pointer: coarse)` asks for both (a laptop with a touch screen).
    pub any_pointer: u8,
    /// `(min-resolution: 2dppx)`, `(max-resolution)`, `(resolution)` and
    /// `(-webkit-device-pixel-ratio)` bounds, in dppx (device pixels per
    /// CSS pixel: [`MediaEnv::resolution`]).
    pub min_resolution: Option<f32>,
    pub max_resolution: Option<f32>,
    /// `(dynamic-range: high)` and `(video-dynamic-range: high)` are
    /// `Some(true)` ([`MediaEnv::high_dynamic_range`]).
    pub high_range: Option<bool>,
}

/// What the `@media` features that do not depend on the viewport ask:
/// how the app runs, what the user asked for and what the window shows.
/// [`StyleIndex::with_supports`] leaves out the rules whose query does not
/// fit, so a change of one of these needs a new index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaEnv {
    pub mode: Mode,
    /// The user asked for less motion: `(prefers-reduced-motion: reduce)`.
    pub reduced_motion: bool,
    /// The user asked for less transparency:
    /// `(prefers-reduced-transparency: reduce)`.
    pub reduced_transparency: bool,
    /// The window does not have the focus: `(window-focus: inactive)`.
    pub window_inactive: bool,
    /// The material the OS draws behind the window: `(window-material: ...)`.
    pub material: Material,
    /// Light or dark: `(prefers-color-scheme: ...)`. Light without a
    /// system that says otherwise (and headless).
    pub color_scheme: ColorScheme,
    /// `(prefers-contrast: ...)`.
    pub contrast: Contrast,
    /// The pointing devices: `(pointer)`, `(hover)`, `(any-pointer)`, `(any-hover)`.
    pub pointer: PointerDevices,
    /// Device pixels per CSS pixel, the window's scale (2 on most HiDPI
    /// screens): `(min-resolution: 2dppx)`.
    pub resolution: f32,
    /// The screen shows a high dynamic range and the app draws it:
    /// `(dynamic-range: high)`. False unless the platform says so.
    pub high_dynamic_range: bool,
}

impl Default for MediaEnv {
    fn default() -> Self {
        MediaEnv { mode: Mode::default(), reduced_motion: false, reduced_transparency: false, window_inactive: false, material: Material::default(), color_scheme: ColorScheme::Light, contrast: Contrast::NoPreference, pointer: PointerDevices::MOUSE, resolution: 1.0, high_dynamic_range: false }
    }
}

impl MediaEnv {
    /// True when the parts of `mq` that do not depend on the viewport hold.
    pub fn fits(&self, mq: &MediaQuery) -> bool {
        mq.mode.is_none_or(|wanted| self.mode.fits(wanted))
            && mq.high_range.is_none_or(|wanted| wanted == self.high_dynamic_range)
            && mq.reduced_motion.is_none_or(|wanted| wanted == self.reduced_motion)
            && mq.reduced_transparency.is_none_or(|wanted| wanted == self.reduced_transparency)
            && mq.window_inactive.is_none_or(|wanted| wanted == self.window_inactive)
            && mq.material.is_none_or(|wanted| wanted.fits(self.material))
            && mq.color_scheme.is_none_or(|wanted| wanted == self.color_scheme)
            && mq.contrast.is_none_or(|wanted| wanted == self.contrast)
            && mq.hover.is_none_or(|wanted| wanted == self.pointer.hover)
            && mq.pointer.is_none_or(|wanted| wanted == self.pointer.pointer)
            && mq.any_hover.is_none_or(|wanted| wanted == self.pointer.any_hover)
            && [Pointer::None, Pointer::Coarse, Pointer::Fine].into_iter().all(|p| mq.any_pointer & PointerDevices::bit(p) == 0 || self.pointer.any(p))
            && mq.min_resolution.is_none_or(|m| self.resolution >= m)
            && mq.max_resolution.is_none_or(|m| self.resolution <= m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
    /// Set for rules inside an `@media` block.
    pub media: Option<Media>,
    pub pos: Pos,
    /// Set for rules inside `@layer`, `@supports` or `@container` blocks
    /// (shared by the rules of one block).
    pub at: Option<std::sync::Arc<AtRules>>,
}

/// The `@layer`, `@supports` and `@container` blocks a rule is in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AtRules {
    /// The cascade layer: `a`, or `a.b` for a layer inside a layer. A
    /// layer without a name has a made-up one that starts with a NUL char.
    pub layer: Option<String>,
    /// The `@supports` condition (nested blocks are joined with `and`).
    pub supports: Option<Supports>,
    /// The `@container` query.
    pub container: Option<ContainerQuery>,
    /// Inside `@starting-style`: the rules hold only for the starting
    /// style of a node that appears (their selectors end with
    /// [`PseudoClass::Starting`]).
    pub starting: bool,
}

/// The condition of an `@supports` block.
#[derive(Clone, Debug, PartialEq)]
pub enum Supports {
    /// `(property: value)`: name in lowercase, value as written.
    Decl(String, String),
    /// `selector(a > b)`
    Selector(String),
    Not(Box<Supports>),
    And(Vec<Supports>),
    Or(Vec<Supports>),
    /// Something this engine does not know: false.
    Unknown,
}

/// `@container [name] (min-width: 400px)`: holds for an element whose
/// nearest container (with that name, when there is one) fits the sizes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContainerQuery {
    pub name: Option<String>,
    /// The condition: bounds for the container's content box (`mode` is
    /// not used) and `style()` queries ([`Media::Style`]).
    pub size: Media,
    /// The query of the `@container` block around this one: both must
    /// hold, each for its own container.
    pub outer: Option<Box<ContainerQuery>>,
}

/// `@property --name { syntax: "<length>"; inherits: false; initial-value: 0px }`
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PropertyRule {
    /// With its `--`.
    pub name: String,
    /// In lowercase, without quotes: `<length>`, `<color>`, `<number>`,
    /// `<percentage>`, `<length-percentage>`, `<integer>`, `<angle>`,
    /// `<time>` or `*`.
    pub syntax: String,
    /// The syntax, read.
    pub types: Syntax,
    pub inherits: bool,
    pub initial: Option<String>,
    pub pos: Pos,
    /// The conditions of the `@import` that brought the rule ([`Gate`]).
    pub when: Option<std::sync::Arc<Gate>>,
}

/// The `syntax` of an `@property` rule: one or more types joined with
/// `|`. No types is `*`: any value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Syntax {
    pub types: Vec<SyntaxPart>,
}

/// One type of a [`Syntax`]: `<length>`, or a list of them (`<length>+`,
/// `<color>#`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntaxPart {
    pub kind: SyntaxKind,
    pub list: SyntaxList,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntaxKind {
    Length,
    Number,
    Integer,
    Percentage,
    LengthPercentage,
    Color,
    Angle,
    Time,
}

/// One value, or a list of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntaxList {
    One,
    /// `+`: separated by spaces.
    Spaces,
    /// `#`: separated by commas.
    Commas,
}

impl Syntax {
    /// `*` (any value).
    pub fn is_universal(&self) -> bool {
        self.types.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
    /// `@keyframes` blocks, in source order.
    pub keyframes: Vec<Keyframes>,
    /// 0 for a normal sheet. Else the rules apply only inside components
    /// whose scope number this is (`Element::type_scope` of the component
    /// node, renderfi uses its type id): `<style scoped>`.
    pub scope: u32,
    /// `@import "file.css";` at the top, in order. The parser only records
    /// them; the engine loads the files (their rules come before `rules`).
    /// A markup `<link rel="stylesheet" href="...">` is a sheet with one import.
    pub imports: Vec<Import>,
    /// Byte spans of the rules and declarations ([`ParseOptions::spans`]),
    /// and the files the rules came from.
    pub spans: Option<Box<SheetSpans>>,
    /// The names of the cascade layers (`@layer`), in the order the sheet
    /// first names them (a later layer wins over an earlier one).
    pub layers: Vec<String>,
    /// `@property` rules, in source order.
    pub properties: Vec<PropertyRule>,
    /// The `@font-face` rules, in order.
    pub font_faces: Vec<FontFace>,
    /// The `@position-try` rules, in order (a later one of a name wins).
    pub position_tries: Vec<PositionTry>,
    /// The `@counter-style` rules, in order (a later one of a name wins).
    pub counter_styles: Vec<CounterStyle>,
    /// The `@custom-media --name (query);` rules, in order (a later one of
    /// a name wins). `@media (--name)` asks them, in every sheet.
    pub custom_media: Vec<CustomMedia>,
}

/// `@position-try --name { top: anchor(bottom); ... }`: a place that an
/// anchored node can try (`position-try-fallbacks: --name`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PositionTry {
    /// With its `--`.
    pub name: String,
    /// Longhands only, and only the properties a place may set: the
    /// insets, the margins, the sizes, `align-self`, `justify-self`,
    /// `position-anchor` and `position-area`.
    pub declarations: Vec<Declaration>,
    pub pos: Pos,
    /// The conditions of the `@import` that brought the rule ([`Gate`]).
    pub when: Option<std::sync::Arc<Gate>>,
}

/// `@custom-media --name (query);`
#[derive(Clone, Debug, PartialEq)]
pub struct CustomMedia {
    /// With its `--`.
    pub name: String,
    pub media: Media,
    /// The conditions of the `@import` that brought the rule ([`Gate`]).
    pub when: Option<std::sync::Arc<Gate>>,
}

/// The conditions of an `@import` (`supports(...)` and the media list)
/// for the at-rules of the file that are not style rules: `@keyframes`,
/// `@font-face`, `@property`, `@position-try`, `@counter-style` and
/// `@custom-media`. Such a rule holds only while its gate holds. (The
/// style rules of the file carry the conditions in their own
/// [`Rule::media`] and [`AtRules::supports`].)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gate {
    pub supports: Option<Supports>,
    pub media: Option<Media>,
}

impl Gate {
    /// Does the gate hold for these settings and this viewport?
    /// `supports` answers `(property: value)` as for `@supports`.
    pub fn holds(&self, env: &MediaEnv, viewport: (f32, f32), supports: &dyn Fn(&str, &str) -> bool) -> bool {
        let reads_selector = |text: &str| crate::selector::parse_selector_list(text, Pos::default()).is_ok();
        self.supports.as_ref().is_none_or(|s| s.eval(supports, &reads_selector)) && self.media.as_ref().is_none_or(|m| m.matches_env(env, viewport))
    }

    /// Does the answer change with the viewport or the settings?
    pub fn reads_media(&self) -> bool {
        self.media.is_some()
    }

    /// The gate of a rule inside a file imported with `imp`: both hold.
    fn inside(imp: &Import, inner: Option<&std::sync::Arc<Gate>>) -> Option<std::sync::Arc<Gate>> {
        if imp.supports.is_none() && imp.media.is_none() {
            return inner.cloned();
        }
        let inner = inner.map(|g| (**g).clone()).unwrap_or_default();
        let supports = match (imp.supports.clone(), inner.supports) {
            (Some(a), Some(b)) => Some(Supports::And(vec![a, b])),
            (a, b) => a.or(b),
        };
        let media = match (imp.media.clone(), inner.media) {
            (Some(a), Some(b)) => Some(a.and(b)),
            (a, b) => a.or(b),
        };
        Some(std::sync::Arc::new(Gate { supports, media }))
    }
}

/// Does the optional gate of a rule hold ([`Gate::holds`])? No gate: yes.
pub fn gate_holds(when: Option<&std::sync::Arc<Gate>>, env: &MediaEnv, viewport: (f32, f32), supports: &dyn Fn(&str, &str) -> bool) -> bool {
    when.is_none_or(|g| g.holds(env, viewport, supports))
}

impl Stylesheet {
    /// The gates of the sheet's at-rules that read the viewport or the
    /// settings (one entry per rule, the same gate may repeat).
    pub fn media_gates(&self) -> impl Iterator<Item = &std::sync::Arc<Gate>> {
        let k = self.keyframes.iter().filter_map(|r| r.when.as_ref());
        let f = self.font_faces.iter().filter_map(|r| r.when.as_ref());
        let p = self.properties.iter().filter_map(|r| r.when.as_ref());
        let t = self.position_tries.iter().filter_map(|r| r.when.as_ref());
        let c = self.counter_styles.iter().filter_map(|r| r.when.as_ref());
        let m = self.custom_media.iter().filter_map(|r| r.when.as_ref());
        k.chain(f).chain(p).chain(t).chain(c).chain(m).filter(|g| g.reads_media())
    }
}

impl Stylesheet {
    /// Add the rules and keyframes of `part` after this sheet's own. The
    /// spans follow when either sheet has them; then `file` is noted as
    /// the file of the added rules (`part`'s own file notes win).
    pub fn append(&mut self, part: &Stylesheet, file: Option<&str>) {
        if self.spans.is_some() || part.spans.is_some() {
            let own_rules = self.rules.len();
            let spans = self.spans.get_or_insert_default();
            // (rules of a sheet without spans get empty ones)
            let first_decl = spans.decls.len() as u32;
            spans.rules.resize(own_rules, RuleSpan { first_decl, ..RuleSpan::default() });
            let base = own_rules as u32;
            let add_file = |spans: &mut SheetSpans, at: u32, name: &str| {
                if spans.files.last().map_or("", |f| f.1.as_str()) != name {
                    spans.files.push((at, name.to_string()));
                }
            };
            add_file(spans, base, file.unwrap_or(""));
            match &part.spans {
                Some(p) => {
                    spans.rules.extend(p.rules.iter().map(|r| RuleSpan { first_decl: r.first_decl + first_decl, ..*r }));
                    spans.decls.extend_from_slice(&p.decls);
                    for (at, name) in &p.files {
                        add_file(spans, base + at, if name.is_empty() { file.unwrap_or("") } else { name });
                    }
                }
                None => spans.rules.resize(own_rules + part.rules.len(), RuleSpan { first_decl, ..RuleSpan::default() }),
            }
        }
        self.rules.extend(part.rules.iter().cloned());
        self.keyframes.extend(part.keyframes.iter().cloned());
        for layer in &part.layers {
            if !self.layers.contains(layer) {
                self.layers.push(layer.clone());
            }
        }
        self.properties.extend(part.properties.iter().cloned());
        self.font_faces.extend(part.font_faces.iter().map(|f| FontFace { base: f.base.clone().or_else(|| file.map(str::to_string)), ..f.clone() }));
        self.position_tries.extend(part.position_tries.iter().cloned());
        self.counter_styles.extend(part.counter_styles.iter().cloned());
        self.custom_media.extend(part.custom_media.iter().cloned());
    }

    /// Put the rules of this sheet (a file an `@import` loaded) in the
    /// `layer()`, `supports()` and media list of that `@import`.
    pub fn wrap_import(&mut self, imp: &Import) {
        if imp.layer.is_none() && imp.supports.is_none() && imp.media.is_none() {
            return;
        }
        let mut shared: Vec<(Option<std::sync::Arc<AtRules>>, std::sync::Arc<AtRules>)> = Vec::new();
        for r in &mut self.rules {
            if imp.layer.is_some() || imp.supports.is_some() {
                // (the rules of one block share their at-rules: so do the wrapped ones)
                let at = match shared.iter().find(|(old, _)| match (old, &r.at) {
                    (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                }) {
                    Some((_, new)) => new.clone(),
                    None => {
                        let mut at = r.at.as_deref().cloned().unwrap_or_default();
                        if let Some(l) = &imp.layer {
                            at.layer = Some(match &at.layer {
                                Some(inner) => format!("{l}.{inner}"),
                                None => l.clone(),
                            });
                        }
                        if let Some(s) = &imp.supports {
                            at.supports = Some(match at.supports.take() {
                                Some(inner) => Supports::And(vec![s.clone(), inner]),
                                None => s.clone(),
                            });
                        }
                        let new = std::sync::Arc::new(at);
                        shared.push((r.at.clone(), new.clone()));
                        new
                    }
                };
                r.at = Some(at);
            }
            if let Some(m) = &imp.media {
                r.media = Some(match r.media.take() {
                    Some(inner) => m.clone().and(inner),
                    None => m.clone(),
                });
            }
        }
        if let Some(l) = &imp.layer {
            self.layers = std::iter::once(l.clone()).chain(self.layers.iter().map(|x| format!("{l}.{x}"))).collect();
        }
        // the other at-rules of the file hold under the same conditions
        if imp.supports.is_some() || imp.media.is_some() {
            type When = Option<std::sync::Arc<Gate>>;
            let mut shared: Vec<(When, When)> = Vec::new();
            let mut gate = |when: &mut When| {
                let same = |a: &When, b: &When| match (a, b) {
                    (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                };
                *when = match shared.iter().find(|(old, _)| same(old, when)) {
                    Some((_, new)) => new.clone(),
                    None => {
                        let new = Gate::inside(imp, when.as_ref());
                        shared.push((when.clone(), new.clone()));
                        new
                    }
                };
            };
            self.keyframes.iter_mut().for_each(|r| gate(&mut r.when));
            self.font_faces.iter_mut().for_each(|r| gate(&mut r.when));
            self.properties.iter_mut().for_each(|r| gate(&mut r.when));
            self.position_tries.iter_mut().for_each(|r| gate(&mut r.when));
            self.counter_styles.iter_mut().for_each(|r| gate(&mut r.when));
            self.custom_media.iter_mut().for_each(|r| gate(&mut r.when));
        }
    }
}

/// A stylesheet file to load: from `@import` or `<link rel="stylesheet">`.
/// An `@font-face` rule: a font file for a family name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontFace {
    /// `font-family`: the name CSS uses for it.
    pub family: String,
    /// `src`: where the font is, tried in order.
    pub src: Vec<FontSrc>,
    /// `font-weight`: the weights it is for (`100 900` for a variable font).
    pub weight: (u16, u16),
    /// `font-style: italic` or `oblique`.
    pub italic: bool,
    /// `unicode-range`: the characters it is used for (inclusive ranges);
    /// empty: all.
    pub ranges: Vec<(u32, u32)>,
    /// `font-display`, as written (empty: auto).
    pub display: String,
    /// `font-variation-settings`, as written (empty: none).
    pub variation_settings: String,
    /// `font-feature-settings`, as written (empty: none).
    pub feature_settings: String,
    /// `font-stretch` (or `font-width`): the widths it is for, as
    /// percentages (`75% 125%` for a variable font). `None`: not given.
    pub stretch: Option<(f32, f32)>,
    /// `size-adjust` as a factor (`92.3%`: 0.923). `None`: not given (1).
    pub size_adjust: Option<f32>,
    /// `ascent-override`, `descent-override`, `line-gap-override` as parts
    /// of the font size (`90%`: 0.9). `None`: `normal` (the font's own).
    pub ascent_override: Option<f32>,
    pub descent_override: Option<f32>,
    pub line_gap_override: Option<f32>,
    /// The file the rule is in, when known: relative urls are from there.
    pub base: Option<String>,
    /// The conditions of the `@import` that brought the rule ([`Gate`]).
    pub when: Option<std::sync::Arc<Gate>>,
    pub pos: Pos,
}

/// One place of an `@font-face` `src`.
#[derive(Clone, Debug, PartialEq)]
pub enum FontSrc {
    /// `url(file) [format(hint)]`: a file of the assets or a URL.
    Url { url: String, format: Option<String> },
    /// `local(name)`: an installed font (with system fonts on).
    Local(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Import {
    pub href: String,
    pub pos: Pos,
    /// `layer(name)`: the rules of the file go in that cascade layer.
    /// `layer` alone: a layer of their own (a name that starts with NUL).
    pub layer: Option<String>,
    /// `supports(...)`: the rules hold only when it holds.
    pub supports: Option<Supports>,
    /// The media list after it: the rules hold only when it holds.
    pub media: Option<Media>,
    /// `<link on-load="...">`: the action sent when the file is loaded.
    pub on_load: Option<String>,
    /// `<link on-error="...">`: the action sent when it cannot be loaded.
    pub on_error: Option<String>,
}

/// One `@keyframes name { from {..} 50% {..} to {..} }` block.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keyframes {
    pub name: String,
    /// (offset 0..1, declarations), sorted by offset.
    pub frames: Vec<(f32, Vec<Declaration>)>,
    pub pos: Pos,
    /// The conditions of the `@import` that brought the rule ([`Gate`]).
    pub when: Option<std::sync::Arc<Gate>>,
}

/// Parse a stylesheet. Recovers per rule (bad rules are skipped and reported).
pub fn parse_stylesheet(src: &str) -> Result<Stylesheet, Vec<Diagnostic>> {
    let (sheet, diags) = parse_stylesheet_partial(src);
    if diags.is_empty() { Ok(sheet) } else { Err(diags) }
}

/// Like [`parse_stylesheet`], but returns the rules that parsed fine together
/// with the diagnostics (useful for live reload: keep styling while the user
/// fixes an error).
pub fn parse_stylesheet_partial(src: &str) -> (Stylesheet, Vec<Diagnostic>) {
    css::parse_stylesheet_at(src, Pos { line: 1, col: 1 }, None, None)
}

/// [`parse_stylesheet_partial`] with options (byte spans).
pub fn parse_stylesheet_with(src: &str, options: ParseOptions) -> (Stylesheet, Vec<Diagnostic>) {
    css::parse_stylesheet_at(src, Pos { line: 1, col: 1 }, options.spans.then_some(0), options.values)
}

/// Parse inline declarations: `"width: 10; color: red"` (the `style` attribute).
pub fn parse_declarations(src: &str) -> Result<Vec<Declaration>, Vec<Diagnostic>> {
    let (decls, diags) = css::parse_declarations_at(src, Pos { line: 1, col: 1 });
    if diags.is_empty() { Ok(decls) } else { Err(diags) }
}

/// Parse an `@media` condition, the text between `@media` and `{`:
/// `"(min-width: 600px) and (renderfi-mode: debug)"`.
pub fn parse_media_query(src: &str) -> Result<Media, Diagnostic> {
    media::parse_media_list(src, Pos { line: 1, col: 1 })
}

/// The condition as CSS text: `(min-width: 600px) and (renderfi-mode: debug)`.
impl fmt::Display for MediaQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let px = |name: &str, v: Option<f32>| v.map(|v| format!("({name}: {v}px)"));
        let parts = [
            px("min-width", self.min_width),
            px("max-width", self.max_width),
            px("min-height", self.min_height),
            px("max-height", self.max_height),
            self.mode.map(|m| format!("(renderfi-mode: {})", m.name())),
            self.reduced_motion.map(|r| format!("(prefers-reduced-motion: {})", if r { "reduce" } else { "no-preference" })),
            self.reduced_transparency.map(|r| format!("(prefers-reduced-transparency: {})", if r { "reduce" } else { "no-preference" })),
            self.window_inactive.map(|r| format!("(window-focus: {})", if r { "inactive" } else { "active" })),
            self.material.map(|m| format!("(window-material: {})", m.name())),
            self.orientation.map(|l| format!("(orientation: {})", if l { "landscape" } else { "portrait" })),
            self.min_aspect.map(|r| format!("(min-aspect-ratio: {r})")),
            self.max_aspect.map(|r| format!("(max-aspect-ratio: {r})")),
            self.color_scheme.map(|c| format!("(prefers-color-scheme: {})", if c == ColorScheme::Dark { "dark" } else { "light" })),
            self.contrast.map(|c| {
                let v = match c {
                    Contrast::NoPreference => "no-preference",
                    Contrast::More => "more",
                    Contrast::Less => "less",
                    Contrast::Custom => "custom",
                };
                format!("(prefers-contrast: {v})")
            }),
            self.hover.map(|h| format!("(hover: {})", if h { "hover" } else { "none" })),
            self.pointer.map(|p| format!("(pointer: {})", pointer_name(p))),
            self.any_hover.map(|h| format!("(any-hover: {})", if h { "hover" } else { "none" })),
            (self.any_pointer != 0).then(|| {
                let kinds = [Pointer::None, Pointer::Coarse, Pointer::Fine].into_iter().filter(|&p| self.any_pointer & PointerDevices::bit(p) != 0);
                kinds.map(|p| format!("(any-pointer: {})", pointer_name(p))).collect::<Vec<_>>().join(" and ")
            }),
            self.min_resolution.map(|r| format!("(min-resolution: {r}dppx)")),
            self.max_resolution.map(|r| format!("(max-resolution: {r}dppx)")),
            self.high_range.map(|h| format!("(dynamic-range: {})", if h { "high" } else { "standard" })),
        ];
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        if parts.is_empty() {
            return f.write_str("all");
        }
        f.write_str(&parts.join(" and "))
    }
}

/// Parse a single selector list: `"box.a > text, #b"`.
pub fn parse_selectors(src: &str) -> Result<Vec<Selector>, Diagnostic> {
    selector::parse_selector_list(src, Pos { line: 1, col: 1 })
}

// ---- matching & cascade -------------------------------------------------------

/// Interaction state bits used by pseudo-classes.
pub mod state {
    pub const HOVER: u32 = 1;
    pub const ACTIVE: u32 = 2;
    pub const FOCUS: u32 = 4;
    pub const DISABLED: u32 = 8;
    pub const CHECKED: u32 = 16;
    /// `:drop-target`.
    pub const DROP_TARGET: u32 = 32;
    /// `:loading`.
    pub const LOADING: u32 = 64;
    pub const VALID: u32 = 128;
    /// Set for both `invalid` and `user-invalid` validity.
    pub const INVALID: u32 = 256;
    pub const USER_INVALID: u32 = 512;
    /// `:focus-within`.
    pub const FOCUS_WITHIN: u32 = 1024;
    /// `:focus-visible`.
    pub const FOCUS_VISIBLE: u32 = 2048;
    /// `:placeholder-shown`.
    pub const PLACEHOLDER_SHOWN: u32 = 4096;
    /// `:target`.
    pub const TARGET: u32 = 16384;
    /// `:broken`.
    pub const BROKEN: u32 = 8192;
    /// `:read-write`: a text field the user can change.
    pub const READ_WRITE: u32 = 32768;
    /// `:dragging`.
    pub const DRAGGING: u32 = 65536;
    /// `:exiting`: removed, and shown until its exit motion ends.
    pub const EXITING: u32 = 1 << 17;
    /// Only while the starting style of a node is made (`@starting-style`).
    pub const STARTING: u32 = 1 << 18;
    /// `:required`: a form control with `required`.
    pub const REQUIRED: u32 = 1 << 19;
    /// `:optional`: a form control that can be required and is not.
    pub const OPTIONAL: u32 = 1 << 20;
    /// `:indeterminate`: `indeterminate` is set (a checkbox in the mixed
    /// state, a progress bar with no value, a radio of a group with no
    /// choice).
    pub const INDETERMINATE: u32 = 1 << 21;
    /// `:in-range`: a control with a `min` or `max` whose value is inside.
    pub const IN_RANGE: u32 = 1 << 22;
    /// `:out-of-range`: the same with a value outside.
    pub const OUT_OF_RANGE: u32 = 1 << 23;
    /// `:default`: `default` is set (the default button of a dialog, a box
    /// that was checked at first).
    pub const DEFAULT: u32 = 1 << 24;
    /// `:user-valid`: valid after the user changed it, or after a submit.
    pub const USER_VALID: u32 = 1 << 25;
    /// `:popover-open`: a popup in the top layer that is not modal.
    pub const POPOVER_OPEN: u32 = 1 << 26;
    /// `:modal`: a node with `modal` (a modal dialog).
    pub const MODAL: u32 = 1 << 27;
    /// `:fullscreen`: the root while the window is fullscreen.
    pub const FULLSCREEN: u32 = 1 << 28;
    /// `:open`: an element that opens and is open (`open` is set: a
    /// details, a dialog; or `expanded` is true).
    pub const OPEN: u32 = 1 << 29;
    /// `:autofill`: a text field that autofill filled in, until the user
    /// edits it (`autofilled` is true).
    pub const AUTOFILL: u32 = 1 << 30;
    /// `:glass-dark`: a small glass with `glass-tint: auto` over a dark
    /// backdrop (`glass-dark` is true; renderfi sets it from what the
    /// renderer measured behind the glass). Not CSS of the web.
    pub const GLASS_DARK: u32 = 1 << 31;
    /// The bits of [`crate::PseudoClass::Form`], which
    /// [`crate::Element::form_state`] gives.
    pub const FORM: u32 = REQUIRED | OPTIONAL | INDETERMINATE | IN_RANGE | OUT_OF_RANGE | DEFAULT | USER_VALID | POPOVER_OPEN | MODAL | FULLSCREEN | OPEN | AUTOFILL | GLASS_DARK;
}

/// The caller's element tree (renderfi's nodes). Cheap to copy (a handle).
///
/// Speed tip: if `attr("class")` returns the class list (space separated),
/// [`StyleIndex::cascade`] looks rules up by those classes directly. It must
/// then list exactly the classes `has_class` accepts. If it returns `None`,
/// the cascade asks `has_class` for every class used in the stylesheets.
pub trait Element: Copy {
    fn tag(&self) -> &str;
    /// The element name the markup wrote, when it is not `tag`: the HTML
    /// preset makes `<input type="date">` a `date-picker`, whose alias is
    /// `input`. A type selector matches either name (but see
    /// [`Compound::types_only`]), with the same specificity. Default: none.
    fn tag_alias(&self) -> Option<&str> {
        None
    }
    /// The name `:nth-of-type()` and the like count by: the alias when
    /// there is one (an `<input type="date">` is an `input` among inputs),
    /// else the tag.
    fn element_name(&self) -> &str {
        self.tag_alias().unwrap_or(self.tag())
    }
    fn id(&self) -> Option<&str>;
    fn has_class(&self, class: &str) -> bool;
    fn attr(&self, name: &str) -> Option<&str>;
    fn parent(&self) -> Option<Self>;
    /// (index among element siblings, number of element siblings). A
    /// `::before` or `::after` node ([`Element::is_pseudo_element`]) is no
    /// sibling: it is not counted.
    fn sibling_position(&self) -> (usize, usize);
    /// The sibling just before this element. Needed by `+`, `~`,
    /// `:nth-of-type()` and `:nth-child(... of S)`; with the default
    /// (none) those never match.
    fn prev_sibling(&self) -> Option<Self> {
        None
    }
    /// The sibling just after this element. Needed by `:has(+ a)`,
    /// `:has(~ a)`, the `:nth-last-*` and `*-of-type` forms that count
    /// from the end, and (with `first_child`) by `:has()`.
    fn next_sibling(&self) -> Option<Self> {
        None
    }
    /// The element is the node of a `::before` or `::after` (its tag is
    /// `pseudo-before` or `pseudo-after`, see [`Generated::tag`]). Only a
    /// selector that names the pseudo-element matches it: for all other
    /// selectors it is no element and no child (`.x > :not(.y)`, `.x *`,
    /// `:is()`). The default looks at the tag; an engine may know faster.
    fn is_pseudo_element(&self) -> bool {
        matches!(self.tag(), "pseudo-before" | "pseudo-after")
    }
    /// The first child. Needed by `:has()` and `:empty`; with the default
    /// (none) every element counts as empty.
    fn first_child(&self) -> Option<Self> {
        None
    }
    /// True if `f` says true for an element below this one (the children
    /// that selectors see, their children and so on; a `::before` or
    /// `::after` node is none). `:has(.a)` asks for it. The default walks
    /// with `first_child` and `next_sibling`; an engine can walk its tree
    /// faster.
    fn any_below(&self, f: &mut dyn FnMut(Self) -> bool) -> bool {
        let next = |x: &Self| std::iter::successors(x.next_sibling(), |y| y.next_sibling()).find(|y| !y.is_pseudo_element());
        let first = self.first_child().and_then(|c| if c.is_pseudo_element() { next(&c) } else { Some(c) });
        let mut at = first;
        while let Some(x) = at {
            if f(x) || x.any_below(f) {
                return true;
            }
            at = next(&x);
        }
        false
    }
    /// The element holds text of its own (an engine where text is a
    /// property, not a child node): it is not `:empty`. Default: no.
    fn has_text(&self) -> bool {
        false
    }
    /// `state::*` bits.
    fn state(&self) -> u32;
    /// `:placeholder-shown`: a text field that is empty. Asked only for
    /// that pseudo-class, so `state` need not work it out for every
    /// element. Default: the `PLACEHOLDER_SHOWN` bit of `state`.
    fn placeholder_shown(&self) -> bool {
        self.state() & state::PLACEHOLDER_SHOWN != 0
    }
    /// The [`state::FORM`] bits (`:required`, `:in-range`, `:modal`, ...).
    /// Asked only for those pseudo-classes. Default: the same bits of `state`.
    fn form_state(&self) -> u32 {
        self.state() & state::FORM
    }
    /// The component node whose inside (its template) this element belongs
    /// to; None for the elements of a document (also for the children a
    /// document puts in a component's slots). Default: None.
    fn host(&self) -> Option<Self> {
        None
    }
    /// The scope number a component node gives its inside: what
    /// `Stylesheet::scope` names. 0 for elements that are not components
    /// (renderfi uses the type id, as only component types have scoped
    /// sheets). Default: 0.
    fn type_scope(&self) -> u32 {
        0
    }
    /// The scope the element is in: its host's scope, 0 in a document.
    fn scope(&self) -> u32 {
        self.host().map_or(0, |h| h.type_scope())
    }
    /// True when the rules of normal sheets (scope 0) apply to this element
    /// too, although it is in a scope: they then match as if there were no
    /// scopes. renderfi sets it inside a sandboxed document that lets the
    /// app's styles in. Default: false.
    fn outer_rules(&self) -> bool {
        false
    }
    /// False when no element of the document has the tag, the id, the
    /// class or the attribute `name` (see [`Name`]). `:has(.a)` is then
    /// false at once, without a walk below the element, and a rule that
    /// needs the name is not tested. An engine that knows the names in
    /// use answers; it may say true for a name no element has, never
    /// false for one that is there. Default: true.
    fn document_may_have(&self, _kind: Name, _name: &str) -> bool {
        true
    }
    /// [`Element::document_may_have`] for a name by its hash
    /// ([`name_hash`]). The cascade asks with this one for the names a
    /// rule needs: it keeps their hashes, so that a rule that is asked
    /// again reads no text. Default: true.
    fn document_may_have_hash(&self, _hash: u32) -> bool {
        true
    }
    /// A place where the cascade keeps, for each rule of the index it
    /// matches with, whether the rule can match anything in the document
    /// ([`Element::document_may_have`] for the names the rule needs). The
    /// engine empties it when the names in use or the index change.
    /// Default: none (every rule is tested).
    fn rule_states(&self) -> Option<&std::cell::RefCell<Vec<u8>>> {
        None
    }
    /// The index asked `n` rules about this element (it ran their
    /// selectors, or looked whether the element has their class): a count
    /// of the work, for an engine that keeps one. Default: not counted.
    fn count_rule_tests(&self, _n: usize) {}
    /// True when `attr("class")` lists exactly the classes `has_class`
    /// accepts (`None`: no class). The [`AncestorFilter`] needs it to know
    /// an element's classes; without it, the filter rejects nothing below
    /// the element. Default: false.
    fn lists_classes(&self) -> bool {
        false
    }
    /// For `@container` rules: the content size of the nearest container
    /// above this element (the nearest with `name`, when one is given).
    /// `None`: there is none, or its size is not known yet; the rules
    /// then do not match. Default: `None`.
    fn container_size(&self, _name: Option<&str>) -> Option<(f32, f32)> {
        None
    }
    /// For `@container style(--name: value)`: does the custom property
    /// `var` of the style container have `value` (`None`: any value)? The
    /// style container is the parent, or the nearest container above with
    /// `name` when one is given. Default: false.
    fn container_style(&self, _name: Option<&str>, _var: &str, _value: Option<&str>) -> bool {
        false
    }
    /// For `@container scroll-state(...)`: the state of the nearest
    /// `container-type: scroll-state` container above this element (the
    /// nearest with `name`, when one is given). `None`: there is none.
    /// Default: `None`.
    fn container_scroll(&self, _name: Option<&str>) -> Option<ScrollState> {
        None
    }
}

/// Match right to left; descendant combinators try every ancestor. This
/// ignores component scopes: it finds nodes inside components too (for
/// tests and tools). The cascade uses the scoped rules of
/// [`matches_in_scope`].
pub fn matches<E: Element>(selector: &Selector, element: E) -> bool {
    selector::matches(selector, element, None)
}

/// Match as a rule of a sheet with scope `scope` does (see
/// `Stylesheet::scope`): a normal sheet (0) sees the elements of the
/// document, not the inside of components; a scoped sheet sees the inside
/// of its component, and the component node only through `:host`.
/// `::part(name)` reaches into a component from the scope the component is in.
pub fn matches_in_scope<E: Element>(selector: &Selector, element: E, scope: u32) -> bool {
    selector::matches(selector, element, Some(scope))
}

/// Custom properties (`--name`) in effect for an element (inherited from its parent).
pub type Vars = HashMap<String, String>;

/// `value` with every `var(--name[, fallback])` replaced from `vars`.
/// `None` when a variable is missing and has no fallback. Keyframes use it:
/// their values are read when they play, with the node's variables.
pub fn substitute_vars<'a>(value: &'a str, vars: &Vars) -> Option<std::borrow::Cow<'a, str>> {
    if !cascade::has_var(value) {
        return Some(std::borrow::Cow::Borrowed(value));
    }
    cascade::substitute_with(value, vars).map(std::borrow::Cow::Owned)
}

/// A keyword every property takes (CSS Cascade 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CssWide {
    Inherit,
    Initial,
    Unset,
    Revert,
    RevertLayer,
}

/// The CSS-wide keyword `value` is, in any case: `inherit`, `initial`,
/// `unset`, `revert` or `revert-layer`.
#[inline]
pub fn css_wide(value: &str) -> Option<CssWide> {
    let b = value.as_bytes();
    if !(5..=12).contains(&b.len()) || !matches!(b[0] | 0x20, b'i' | b'u' | b'r') {
        return None;
    }
    const ALL: [(&str, CssWide); 5] = [("inherit", CssWide::Inherit), ("initial", CssWide::Initial), ("unset", CssWide::Unset), ("revert", CssWide::Revert), ("revert-layer", CssWide::RevertLayer)];
    ALL.iter().find(|(k, _)| value.eq_ignore_ascii_case(k)).map(|(_, w)| *w)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cascaded {
    /// Winning declarations (name -> value, `var()` substituted), excluding
    /// custom properties: an `all` first (its value is for every property
    /// not named after it), then the others by name, the normal ones
    /// before the `!important` ones.
    pub declarations: Vec<(String, String)>,
    /// The names of the declarations that won as `!important`.
    pub important: Vec<String>,
    /// Custom properties for this element: the parent's, overridden by its own.
    pub vars: Vars,
}

/// Rules indexed for fast matching (by the rightmost compound's id, class or tag).
#[derive(Clone, Debug, Default)]
pub struct StyleIndex {
    inner: cascade::Index,
}

/// Which kinds of selectors the rules of a [`StyleIndex`] use that make a
/// change at one node matter outside its subtree. All false for sheets
/// with plain selectors: then nothing extra is restyled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reach {
    /// `+` or `~` somewhere: a change of a node's classes, id or
    /// attributes can change the siblings after it.
    pub siblings: bool,
    /// `:nth-child(... of S)` somewhere: such a change can change every
    /// sibling.
    pub nth_of: bool,
    /// `:has()` somewhere: a change can change an ancestor
    /// ([`StyleIndex::is_has_subject`]).
    pub has: bool,
    /// A `:has()` argument with `+` or `~`: the subject can also be a
    /// sibling before the changed node, or before one of its ancestors.
    pub has_siblings: bool,
    /// `:placeholder-shown` somewhere.
    pub placeholder: bool,
    /// `:empty` somewhere: it reads the text of an element too
    /// ([`Element::has_text`]).
    pub empty: bool,
}

/// What the stable rules of a [`StyleIndex`] read of an element, besides
/// what they always read: the tag, the id, the classes, the state bits of
/// [`StyleIndex::state_bits`], [`Element::scope`], [`Element::type_scope`],
/// [`Element::outer_rules`], and whether the element is the root.
///
/// Two elements match the same stable rules when they agree on all of
/// this, and so do their parents, their parents' parents, and so on up to
/// the root. So an engine can match the stable rules once for many alike
/// elements (the rows of a list, the insides of the instances of a
/// component) and keep the result: see
/// [`StyleIndex::matching_stable_into`]. The other rules
/// ([`StyleIndex::add_volatile`]) look at siblings, children, sizes or
/// text, and are matched for every element.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StableInputs {
    /// The attributes some stable selector reads (with `dir` and `lang`
    /// for `:dir()` and `:lang()`).
    pub attrs: Vec<String>,
    /// For each of `attrs`: the values the selectors compare it with
    /// (`[a=v]`). An empty list: they only ask whether it is set (`[a]`).
    /// None: one reads more of the value (`[a^=v]`, `:lang()`), so every
    /// value is another one. With a list, two elements whose values are
    /// both not in it are the same for the stable rules (a label, an
    /// address that differs from row to row).
    pub values: Vec<Option<Vec<String>>>,
    /// `:first-child`, `:last-child` or `:only-child` is used: whether
    /// the element is the first and the last child counts.
    pub edges: bool,
    /// `:empty` is used: whether the element has children counts.
    pub empty: bool,
    /// The compounds that ask for the first or the last child and are
    /// not the subject of their selector (`.page:first-child` in
    /// `.page:first-child > .cover`), with their tag, id and classes
    /// only. Whether an element is the first or the last child counts
    /// for the elements below it only when it fits one of these
    /// ([`StableInputs::edge_counts_below`]). For the element itself it
    /// always counts (`edges`).
    pub edges_above: Vec<Compound>,
}

impl StableInputs {
    /// Does it count for the elements below `el` whether `el` is the
    /// first or the last child? False: no stable rule can tell an
    /// element below a last child from one below another child like it.
    /// So the rows of a list share what is kept for them, also the last
    /// row.
    pub fn edge_counts_below<E: Element>(&self, el: E) -> bool {
        self.edges_above.iter().any(|c| selector::compound_matches(c, el))
    }

    /// Note the compounds of `sel` with `:first-child`, `:last-child` or
    /// `:only-child` that are about an element above the subject
    /// (`subject`: the last compound of `sel` is the subject of a rule).
    fn note_edges_above(&mut self, sel: &Selector, subject: bool) {
        let n = sel.parts.len();
        for (k, c) in sel.parts.iter().enumerate() {
            let here = subject && k + 1 == n;
            if !here && c.pseudo.iter().any(|p| matches!(p, PseudoClass::FirstChild | PseudoClass::LastChild | PseudoClass::OnlyChild)) {
                let names = Compound { tag: c.tag.clone(), id: c.id.clone(), classes: c.classes.clone(), ..Compound::default() };
                if !self.edges_above.contains(&names) {
                    self.edges_above.push(names);
                }
            }
            for p in &c.pseudo {
                match p {
                    // (the last compound of an argument is about the element of this compound)
                    PseudoClass::Not(list) | PseudoClass::Is(list) | PseudoClass::Where(list) => list.iter().for_each(|s| self.note_edges_above(s, here)),
                    PseudoClass::Has(list) => list.iter().for_each(|r| self.note_edges_above(&r.selector, false)),
                    PseudoClass::Nth(nth) => nth.of.iter().flatten().for_each(|s| self.note_edges_above(s, false)),
                    PseudoClass::InScope(s) => s.root.iter().chain(&s.limit).for_each(|s| self.note_edges_above(s, false)),
                    _ => {}
                }
            }
        }
    }

    /// Note what `sel` (a stable selector) reads.
    pub(crate) fn note(&mut self, sel: &Selector) {
        self.note_edges_above(sel, true);
        // (`value`: what the selector compares the attribute with; None: it reads all of it)
        fn add(name: &str, value: Option<Option<&str>>, attrs: &mut Vec<String>, values: &mut Vec<Option<Vec<String>>>) {
            let at = attrs.iter().position(|a| a == name).unwrap_or_else(|| {
                attrs.push(name.to_string());
                values.push(Some(Vec::new()));
                attrs.len() - 1
            });
            match (value, &mut values[at]) {
                (None, slot) => *slot = None,
                (Some(Some(v)), Some(list)) if !list.iter().any(|x| x == v) => list.push(v.to_string()),
                _ => {}
            }
        }
        sel.visit(&mut |c| {
            for a in &c.attrs {
                let value = match a {
                    AttrMatch::Exists(_) => Some(None),
                    AttrMatch::Equals(_, v) => Some(Some(v.as_str())),
                    AttrMatch::Op(..) => None,
                };
                add(a.name(), value, &mut self.attrs, &mut self.values);
            }
            for p in &c.pseudo {
                match p {
                    PseudoClass::FirstChild | PseudoClass::LastChild | PseudoClass::OnlyChild => self.edges = true,
                    PseudoClass::Empty => self.empty = true,
                    PseudoClass::Dir(_) => add("dir", None, &mut self.attrs, &mut self.values),
                    PseudoClass::Lang(_) => add("lang", None, &mut self.attrs, &mut self.values),
                    PseudoClass::State(_) => add("states", None, &mut self.attrs, &mut self.values),
                    _ => {}
                }
            }
        });
    }
}

/// One rule that matches an element ([`StyleIndex::matched_rules`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatchedRule {
    /// Index of the rule's sheet in the list the index was made from.
    pub sheet: u32,
    /// Index of the rule in `Stylesheet::rules` of that sheet.
    pub rule: u32,
}

impl StyleIndex {

    /// Index `sheets` (order matters: later sheets win ties) for release
    /// mode: see [`StyleIndex::for_mode`].
    pub fn new(sheets: &[Stylesheet]) -> StyleIndex {
        StyleIndex::for_mode(sheets, Mode::Release)
    }

    /// Index `sheets` for an app in `mode`: rules inside `@media
    /// (renderfi-mode: ...)` blocks that do not fit the mode are left out
    /// here, so they cost nothing afterwards.
    pub fn for_mode(sheets: &[Stylesheet], mode: Mode) -> StyleIndex {
        StyleIndex::for_env(sheets, MediaEnv { mode, ..MediaEnv::default() })
    }

    /// [`StyleIndex::for_mode`] that also answers
    /// `(prefers-reduced-motion: ...)`: see [`MediaEnv`].
    pub fn for_env(sheets: &[Stylesheet], env: MediaEnv) -> StyleIndex {
        // without the engine's property tables: every declaration counts as known
        StyleIndex::with_supports(sheets, env, &|_, _| true)
    }

    /// [`StyleIndex::for_env`] with the answer to `@supports (name:
    /// value)`: `supports(name, value)` says if the engine takes that
    /// declaration. Rules in `@supports` blocks whose condition fails are
    /// left out here. (`selector(...)` is answered by this crate's parser.)
    pub fn with_supports(sheets: &[Stylesheet], env: MediaEnv, supports: &dyn Fn(&str, &str) -> bool) -> StyleIndex {
        StyleIndex::with_supports_of(&sheets.iter().collect::<Vec<_>>(), env, (0.0, 0.0), supports)
    }

    /// [`StyleIndex::with_supports`] for sheets that are kept somewhere
    /// else (shared behind an `Arc`, say): no sheet is copied. `viewport`
    /// is for the media lists of `@import`s that gate `@property`,
    /// `@counter-style` and `@custom-media` rules ([`Gate`]); the caller
    /// makes a new index when such an answer changes.
    pub fn with_supports_of(sheets: &[&Stylesheet], env: MediaEnv, viewport: (f32, f32), supports: &dyn Fn(&str, &str) -> bool) -> StyleIndex {
        StyleIndex { inner: cascade::Index::new(sheets, env, viewport, supports) }
    }

    /// Say that the type selectors of the sheets with these numbers (their
    /// places in the list the index was made from) name node types only:
    /// they do not match an element by its [`Element::tag_alias`]. A skin
    /// written for the engine's types says so: its `input` is the text
    /// field type, not the `date-picker` that the HTML preset makes of an
    /// `<input type="date">`. The type selectors of the other sheets match
    /// both names, as a page's `input` matches every input in a browser.
    pub fn set_types_only(&mut self, sheets: &[usize]) {
        self.inner.set_types_only(sheets);
    }

    /// Check the values of the custom properties that `@property` gives a
    /// type: a value that does not fit is dropped in the cascade (the
    /// property keeps its inherited or initial value). Without a check
    /// every value is taken.
    pub fn check_values(&mut self, check: ValueCheck) {
        self.inner.values = Some(check);
    }

    /// True when some rule is in an `@container` block.
    pub fn has_container_queries(&self) -> bool {
        !self.inner.containers.is_empty() || self.inner.cq_units
    }

    /// Which `@container` queries a container with these names (space
    /// separated) and this content size fits, as one number: while it
    /// stays the same, a new size changes no element's cascade.
    pub fn container_state(&self, names: &str, size: (f32, f32)) -> u64 {
        self.inner.container_state(names, size)
    }

    /// The rules that match `element` in a `viewport`, in cascade order
    /// (lowest first: by specificity, then source order). For tools; the
    /// cascade itself does not use it.
    pub fn matched_rules<E: Element>(&self, element: E, viewport: (f32, f32)) -> Vec<MatchedRule> {
        self.inner.matched_rules(element, viewport)
    }
    /// True if a change of the `bits` states (`state::*`) of `element` can
    /// change any style. Lets a state change restyle only what it can affect
    /// (pressing a node gives :active to every ancestor, but few rules care).
    pub fn reacts_to_state<E: Element>(&self, element: E, bits: u32) -> bool {
        self.inner.reacts_to_state(element, bits)
    }

    /// Add to `out` what `change` of `element` can restyle: the element,
    /// elements below or beside it that could match, its ancestors, or
    /// (when the rules cannot be followed) its whole subtree. Worked out
    /// from the selectors when the index was made; a state change also
    /// checks the rest of each compound that uses the state against the
    /// element. See [`Invalidation`].
    pub fn invalidation<E: Element>(&self, element: E, change: Change, out: &mut Invalidation) {
        self.inner.sets.invalidation(element, change, out)
    }

    /// Every state bit (`state::*`) some selector uses. A change of other
    /// states changes no style.
    pub fn state_bits(&self) -> u32 {
        self.inner.state_bits
    }

    /// Which selectors reach past an element's own subtree (see
    /// [`Reach`]). An engine that restyles only what changed widens the
    /// restyle by these.
    pub fn reach(&self) -> Reach {
        self.inner.reach
    }

    /// True when some `::before` or `::after` rule sets `content`. Without
    /// one the engine makes no generated nodes and never asks for their
    /// content (a rule that only styles them, as the reset `*::before {
    /// box-sizing: border-box }`, makes none).
    pub fn has_generated(&self) -> bool {
        self.inner.has_generated()
    }

    /// True if some rule sets a `counter-*` property or shows a counter
    /// or a quote in its `content`.
    pub fn uses_counters(&self) -> bool {
        self.inner.counters
    }

    /// The `@counter-style` rules of the sheets (empty without one).
    pub fn counter_styles(&self) -> &CounterStyles {
        &self.inner.counter_styles
    }

    /// Could a `::before` or `::after` rule fit `host` at all? False: none
    /// is filed under its id, classes or tag (and none under no name), so
    /// it has no generated nodes. A quick test, no selector is matched.
    pub fn generated_may_fit<E: Element>(&self, host: E) -> bool {
        self.inner.generated_may_fit(host)
    }

    /// The `content` value the `::before` or `::after` rules give the
    /// generated node of `host` (`var()` replaced with `vars`, the
    /// variables of `host`). `None`: no such rule matches, or none sets
    /// `content`. Read the value with [`content_text`].
    pub fn generated_content<E: Element>(&self, host: E, which: Generated, viewport: (f32, f32), vars: &Vars) -> Option<String> {
        self.inner.generated_content(host, which, viewport, vars)
    }

    /// Do the `::before` or `::after` rules that fit `host` make its
    /// generated node a box of its own: a `display` that is not inline,
    /// or `position: absolute` or `fixed`? (Read before the node is
    /// styled: the HTML preset puts an inline one in the line of words.)
    pub fn generated_is_box<E: Element>(&self, host: E, which: Generated, viewport: (f32, f32)) -> bool {
        self.inner.generated_is_box(host, which, viewport)
    }

    /// The winning value of the property `name` that the rules matching
    /// `element` declare, as written (lowercase); None when none sets it.
    /// It matches the element against the rules: for a question about a
    /// node before its first styles (the `display` of the host of a
    /// generated node), not for every node.
    pub fn declared<E: Element>(&self, element: E, viewport: (f32, f32), name: &str) -> Option<String> {
        self.inner.declared(element, viewport, name)
    }

    /// Is some `::before` or `::after` rule in an `@container`, or does
    /// the `content` of one read a variable (`var()`, `if()`)? When none
    /// does, [`StyleIndex::generated_content`] gives the same for an
    /// element before and after it is styled and laid out.
    pub fn generated_reads_styles(&self) -> bool {
        self.inner.generated_reads_styles()
    }

    /// The attribute names the `content` values of `::before` and `::after`
    /// rules read with `attr()`: a change of one changes the generated text.
    pub fn generated_attrs(&self) -> Vec<String> {
        self.inner.generated_attrs()
    }

    /// True when some rule has `::first-line`, `::first-letter` or
    /// `::placeholder`. Without one the engine never asks for
    /// [`StyleIndex::text_pseudo_matched`].
    pub fn has_text_pseudo(&self) -> bool {
        self.inner.has_text_pseudo()
    }

    /// The `::first-line` (or `::first-letter` or `::placeholder`, as
    /// `which` says) rules that fit `host`, in cascade order, as (sort key, rule index) into
    /// `matched` (cleared first). Pass them to [`StyleIndex::cascade_matched`]
    /// for the declarations.
    pub fn text_pseudo_matched<E: Element>(&self, host: E, which: Generated, viewport: (f32, f32), matched: &mut Vec<(u64, u32)>) {
        self.inner.text_pseudo_matched(host, which, viewport, matched)
    }

    /// True if some rule has `:has()` on a compound that fits `element`
    /// (its states and the `:has()` itself not looked at): a change below
    /// the element (or after it, see [`Reach::has_siblings`]) can change
    /// its style.
    pub fn is_has_subject<E: Element>(&self, element: E) -> bool {
        self.inner.is_has_subject(element)
    }

    /// Every `:has()` argument of the rules. [`Invalidation::has`] names
    /// them by their place in this list. After a child list change, ask
    /// each one whether a child that was added or removed can match it
    /// ([`HasRule::could_match`]).
    pub fn has_rules(&self) -> &[HasRule] {
        &self.inner.sets.has_rules
    }

    /// True if some rule has a compound with a state (`:hover` ...) left
    /// of a `+` or `~` that fits `element` (the state not looked at): a
    /// state change of the element can change the style of the siblings
    /// after it.
    pub fn is_sibling_state_source<E: Element>(&self, element: E) -> bool {
        self.inner.is_sibling_state_source(element)
    }

    /// The CSS cascade for one element: matching rules (media evaluated against
    /// `viewport`), ordered by importance, specificity and source order, then the
    /// inline declarations (which beat normal rules), then `var(--x, fallback)`
    /// substitution using `parent_vars` plus this element's custom properties.
    ///
    /// Order, lowest to highest: normal rule declarations (by specificity,
    /// then source order), inline declarations, `!important` rule
    /// declarations, `!important` inline declarations. A declaration whose
    /// `var()` cannot be resolved is dropped (CSS: invalid at computed-value
    /// time), so the property is unset rather than taken from a lower rule.
    pub fn cascade<E: Element>(&self, element: E, viewport: (f32, f32), inline: &[Declaration], parent_vars: &Vars) -> Cascaded {
        self.inner.cascade(element, viewport, inline, parent_vars)
    }

    /// Which `@media` rules hold for `viewport`, as one number: while it
    /// stays the same, a new viewport size changes no element's cascade.
    pub fn media_state(&self, viewport: (f32, f32)) -> u64 {
        self.inner.media_state(viewport)
    }

    /// The same cascade without copying (for engines styling many nodes per
    /// frame): winning declarations go to `out` (cleared first) as borrowed
    /// names and values, with whether they won as `!important`; only
    /// `var()` substitution allocates. Returns the element's variables only
    /// when it defines its own; `None` means "the same as `parent_vars`",
    /// so callers can share the parent's map.
    pub fn cascade_into<'a, E: Element>(
        &'a self,
        element: E,
        viewport: (f32, f32),
        inline: &'a [Declaration],
        parent_vars: &Vars,
        out: &mut Vec<Won<'a>>,
    ) -> Option<Vars> {
        self.inner.cascade_into(element, viewport, inline, parent_vars, out)
    }

    /// The first step of [`StyleIndex::cascade_into`] alone: the rules
    /// that match `element`, in cascade order, as (sort key, rule number)
    /// into `matched` (cleared first). The numbers mean something only
    /// for this index. With `filter` (the
    /// element's ancestors, pushed during a walk down the tree),
    /// descendant selectors that need a name no ancestor has are rejected
    /// at once.
    pub fn matching_into<E: Element>(&self, element: E, viewport: (f32, f32), filter: Option<&AncestorFilter>, matched: &mut Vec<(u64, u32)>) {
        self.inner.matching_into(element, viewport, filter, matched)
    }

    /// [`StyleIndex::matching_into`] for the stable rules only: the
    /// result depends only on what [`StyleIndex::stable_inputs`] says, so
    /// it can be kept and used for alike elements. Add the other rules
    /// with [`StyleIndex::add_volatile`] (for every element).
    pub fn matching_stable_into<E: Element>(&self, element: E, viewport: (f32, f32), filter: Option<&AncestorFilter>, matched: &mut Vec<(u64, u32)>) {
        self.inner.matching_stable_into(element, viewport, filter, matched)
    }

    /// Add the rules that [`StyleIndex::matching_stable_into`] leaves out
    /// and that match `element` to `matched`, which stays in cascade order.
    pub fn add_volatile<E: Element>(&self, element: E, viewport: (f32, f32), filter: Option<&AncestorFilter>, matched: &mut Vec<(u64, u32)>) {
        self.inner.add_volatile(element, viewport, filter, matched)
    }

    /// The rules of [`StyleIndex::add_volatile`] that can match an
    /// element like `element`, into `out` (cleared first): those whose
    /// selector agrees with what [`StyleIndex::stable_inputs`] says of the
    /// element and its ancestors. Alike elements have the same list, so
    /// it can be kept with the stable rules. Give it to
    /// [`StyleIndex::add_candidates`]. With `filter` (the names of the
    /// ancestors of `element`), a rule that needs a name none of them
    /// has is left out without a test.
    pub fn volatile_candidates<E: Element>(&self, element: E, filter: Option<&AncestorFilter>, out: &mut Vec<u32>) {
        self.inner.volatile_candidates(element, filter, out)
    }

    /// [`StyleIndex::add_volatile`], but only the rules in `candidates`
    /// are tested (from [`StyleIndex::volatile_candidates`] for an
    /// element alike `element`). The result is the same.
    pub fn add_candidates<E: Element>(&self, element: E, viewport: (f32, f32), filter: Option<&AncestorFilter>, candidates: &[u32], matched: &mut Vec<(u64, u32)>) {
        self.inner.add_candidates(element, viewport, filter, candidates, matched)
    }

    /// What the stable rules read of an element (see [`StableInputs`]).
    pub fn stable_inputs(&self) -> &StableInputs {
        &self.inner.inputs
    }

    /// The rest of [`StyleIndex::cascade_into`] for the rules found by
    /// [`StyleIndex::matching_into`]. Elements with the same matched
    /// rules, inline declarations and parent variables get the same
    /// result, so an engine can keep it and skip this step for them.
    /// Are there rules for the elements inside SVG pictures (`.icon
    /// circle { fill: red }`, `.m .hid { display: none }`)? A rule reaches
    /// into a picture when it sets one of [`SHAPE_PROPERTIES`] (or a custom
    /// property) and its last compound names an SVG element (`path`,
    /// `circle`, `rect`, `g` ...; not `text` or `image`, which are node
    /// types) or no type at all.
    pub fn has_shape_rules(&self) -> bool {
        self.inner.has_shape_rules()
    }

    /// The declarations those rules give `element`, an element of a
    /// picture whose parents lead to the svg node and on up the tree, with
    /// the classes `classes`: the normal ones in cascade order, then the
    /// `!important` ones. Only [`SHAPE_PROPERTIES`] and custom properties.
    ///
    /// `may_have`: whether the document or the picture has an element with
    /// a name (a tag, an id, a class, an attribute). A rule that needs a
    /// name that is nowhere is passed over without a test: the rules of a
    /// large app are mostly for other screens. `None`: every rule is tested.
    pub fn shape_declarations<E: Element>(&self, element: E, classes: &[&str], viewport: (f32, f32), may_have: Option<MayHave>) -> Vec<&Declaration> {
        self.inner.shape_declarations(element, classes, viewport, may_have)
    }

    pub fn cascade_matched<'a>(&'a self, matched: &[(u64, u32)], inline: &'a [Declaration], parent_vars: &Vars, out: &mut Vec<Won<'a>>) -> Option<Vars> {
        self.inner.cascade_matched(matched, inline, parent_vars, out)
    }

    /// What [`StyleIndex::cascade_matched`] reads of the parent's
    /// variables for these rules and inline declarations: nothing, some
    /// variables by name, or any. When the variables above an element
    /// change but none of those it reads, an engine can keep its result.
    pub fn var_reads(&self, matched: &[(u64, u32)], inline: &[Declaration]) -> VarReads {
        self.inner.var_reads(matched, inline)
    }

    /// Does an `@container` query of the rules ask `style()`? Then the
    /// rules that match an element depend on the variables of the
    /// containers above it, and a change of variables must match again.
    pub fn has_style_queries(&self) -> bool {
        self.inner.has_style_queries()
    }
}

/// The CSS name of a pointer accuracy.
fn pointer_name(p: Pointer) -> &'static str {
    match p {
        Pointer::None => "none",
        Pointer::Coarse => "coarse",
        Pointer::Fine => "fine",
    }
}
