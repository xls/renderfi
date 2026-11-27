//! rf-markup: the renderfi markup language (an HTML subset) and CSS.
//!
//! Zero dependencies and independent of rf-core: this crate parses text into
//! plain data and matches selectors through the [`Element`] trait. renderfi
//! maps elements to reflected node types and declarations to properties.
//!
//! Markup:
//! ```html
//! <box id="root" class="panel dark" style="padding: 8">
//!   <style> .panel > text { color: var(--fg, #ddd) } </style>
//!   <text>Hello &amp; welcome</text>
//!   Loose text becomes an anonymous text node.
//!   <viewport-3d camera="persp" on-click="select" items={scene.nodes} />
//! </box>
//! ```
//! Tag names are node type names (any `[a-z][a-z0-9-]*`); attribute names are
//! property names. There is no scripting, ever.

use std::collections::HashMap;
use std::fmt;

mod cascade;
mod css;
mod cursor;
mod invalidation;
mod markup;
mod selector;

pub use invalidation::{AncestorFilter, Change, Invalidation, Targets};

pub use rf_util::Mode;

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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParseOptions {
    /// Keep the byte spans of elements, attributes, rules and declarations
    /// ([`Document::spans`], [`Stylesheet::spans`]). Tools that show
    /// "theme.css:42" or write changes back into files need them. Off by
    /// default: nothing is stored.
    pub spans: bool,
}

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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PseudoClass {
    Hover,
    Active,
    Focus,
    /// `:focus-visible`: the focus came from the keyboard or from code, or the node takes text.
    FocusVisible,
    Disabled,
    Checked,
    /// `:drop-target`: a drag from another app or window is over the node, and it takes the drop.
    DropTarget,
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttrMatch {
    /// `[name]`
    Exists(String),
    /// `[name=value]`
    Equals(String, String),
}

impl AttrMatch {
    /// The attribute's name.
    pub fn name(&self) -> &str {
        match self {
            AttrMatch::Exists(n) | AttrMatch::Equals(n, _) => n,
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
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
    /// Set for rules inside an `@media` block.
    pub media: Option<MediaQuery>,
    pub pos: Pos,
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
    }
}

/// A stylesheet file to load: from `@import` or `<link rel="stylesheet">`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Import {
    pub href: String,
    pub pos: Pos,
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
    css::parse_stylesheet_at(src, Pos { line: 1, col: 1 }, None)
}

/// [`parse_stylesheet_partial`] with options (byte spans).
pub fn parse_stylesheet_with(src: &str, options: ParseOptions) -> (Stylesheet, Vec<Diagnostic>) {
    css::parse_stylesheet_at(src, Pos { line: 1, col: 1 }, options.spans.then_some(0))
}

/// Parse inline declarations: `"width: 10; color: red"` (the `style` attribute).
pub fn parse_declarations(src: &str) -> Result<Vec<Declaration>, Vec<Diagnostic>> {
    let (decls, diags) = css::parse_declarations_at(src, Pos { line: 1, col: 1 });
    if diags.is_empty() { Ok(decls) } else { Err(diags) }
}

/// Parse an `@media` condition, the text between `@media` and `{`:
/// `"(min-width: 600px) and (renderfi-mode: debug)"`.
pub fn parse_media_query(src: &str) -> Result<MediaQuery, Diagnostic> {
    css::parse_media(src, Pos { line: 1, col: 1 })
}

/// The condition as CSS text: `(min-width: 600px) and (renderfi-mode: debug)`.
impl fmt::Display for MediaQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let px = |name: &str, v: Option<f32>| v.map(|v| format!("({name}: {v}px)"));
        let parts = [px("min-width", self.min_width), px("max-width", self.max_width), px("min-height", self.min_height), px("max-height", self.max_height), self.mode.map(|m| format!("(renderfi-mode: {})", m.name()))];
        let parts: Vec<String> = parts.into_iter().flatten().collect();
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
    /// `:focus-visible`.
    pub const FOCUS_VISIBLE: u32 = 1024;
}

/// The caller's element tree (renderfi's nodes). Cheap to copy (a handle).
///
/// Speed tip: if `attr("class")` returns the class list (space separated),
/// [`StyleIndex::cascade`] looks rules up by those classes directly. It must
/// then list exactly the classes `has_class` accepts. If it returns `None`,
/// the cascade asks `has_class` for every class used in the stylesheets.
pub trait Element: Copy {
    fn tag(&self) -> &str;
    fn id(&self) -> Option<&str>;
    fn has_class(&self, class: &str) -> bool;
    fn attr(&self, name: &str) -> Option<&str>;
    fn parent(&self) -> Option<Self>;
    /// (index among element siblings, number of element siblings).
    fn sibling_position(&self) -> (usize, usize);
    /// `state::*` bits.
    fn state(&self) -> u32;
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
    /// True when `attr("class")` lists exactly the classes `has_class`
    /// accepts (`None`: no class). The [`AncestorFilter`] needs it to know
    /// an element's classes; without it, the filter rejects nothing below
    /// the element. Default: false.
    fn lists_classes(&self) -> bool {
        false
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cascaded {
    /// Winning declarations (name -> value, `var()` substituted), excluding
    /// custom properties, in a deterministic order (sorted by name).
    pub declarations: Vec<(String, String)>,
    /// Custom properties for this element: the parent's, overridden by its own.
    pub vars: Vars,
}

/// Rules indexed for fast matching (by the rightmost compound's id, class or tag).
#[derive(Clone, Debug, Default)]
pub struct StyleIndex {
    inner: cascade::Index,
    /// Unique per index made (copies keep it): rule numbers from
    /// [`StyleIndex::match_rules`] mean the same rules while it is the same.
    id: u64,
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
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        StyleIndex { inner: cascade::Index::new(sheets, mode), id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) }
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

    /// A number that is different for every index made (a copy has the
    /// same). Rule numbers of [`StyleIndex::match_rules`] can be compared
    /// while it stays the same.
    pub fn id(&self) -> u64 {
        self.id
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

    /// Step 1 of [`StyleIndex::cascade_into`]: the rules that match
    /// `element`, in cascade order, as rule numbers into `out` (cleared
    /// first). Two elements with the same list (and the same parent
    /// variables) get the same declarations, so engines can share them.
    /// With `filter` (the element's ancestors, pushed during a walk down
    /// the tree), descendant selectors that need a name no ancestor has
    /// are rejected at once.
    pub fn match_rules<E: Element>(&self, element: E, viewport: (f32, f32), filter: Option<&AncestorFilter>, out: &mut Vec<u32>) {
        self.inner.match_rules(element, viewport, filter, out)
    }

    /// Steps 2 and 3 of [`StyleIndex::cascade_into`] for the rules found
    /// by [`StyleIndex::match_rules`]: importance, inline declarations and
    /// `var()` substitution. Same result as `cascade_into`.
    pub fn cascade_rules<'a>(&'a self, rules: &[u32], inline: &'a [Declaration], parent_vars: &Vars, out: &mut Vec<(&'a str, std::borrow::Cow<'a, str>)>) -> Option<Vars> {
        self.inner.cascade_rules(rules, inline, parent_vars, out)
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
    /// names and values; only `var()` substitution allocates. Returns the
    /// element's variables only when it defines its own; `None` means "the
    /// same as `parent_vars`", so callers can share the parent's map.
    pub fn cascade_into<'a, E: Element>(
        &'a self,
        element: E,
        viewport: (f32, f32),
        inline: &'a [Declaration],
        parent_vars: &Vars,
        out: &mut Vec<(&'a str, std::borrow::Cow<'a, str>)>,
    ) -> Option<Vars> {
        self.inner.cascade_into(element, viewport, inline, parent_vars, out)
    }
}
