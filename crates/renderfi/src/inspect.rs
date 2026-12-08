//! What tools (an inspector, a layout editor, a test driver) ask the
//! engine, and nothing an app pays for when no tool asks:
//!
//! - the mode ([`Ui::mode`]): release, debug or editor;
//! - source positions ([`Ui::node_source`]): the file, line, column and
//!   byte spans of the markup element a node came from. Kept only in debug
//!   and editor mode, or when asked for ([`Ui::set_source_positions`]);
//! - the rules that match a node, in cascade order, with what each
//!   declaration does ([`Ui::matched_styles`]);
//! - live style edits ([`Ui::edit_style`]): a list of changes laid over
//!   the stylesheets. The sheets themselves stay as they were loaded, so
//!   every edit can be listed, taken back, and written out as a diff;
//! - the highlight, the box model and picking ([`Ui::set_highlight`],
//!   [`Ui::box_model`], [`Ui::node_at`]).

use crate::frame::{BoxModel, DebugOverlay, El, ElEnv, Highlight, Mark, fmt_value};
use crate::{Diagnostic, Error, Mode, NodeId, Ui, Value, flags};
use rf_markup::{AttrSpan, DeclSpan, Declaration, Document, NodeKind, NodeSpan, ParseOptions, Pos, Rule, RuleSpan, Stylesheet};
use rf_util::FastMap;
use std::fmt::Write;
use std::sync::Arc;

/// The stylesheet that holds the rules a tool adds ([`Ui::add_style_rule`]).
/// It is the last sheet of the cascade.
pub const TOOL_SHEET: &str = "rf-inspector";

/// What the tools keep in a [`Ui`].
#[derive(Default)]
pub(crate) struct ToolState {
    /// Keep source positions: `None` follows the mode.
    positions: Option<bool>,
    /// The markup node each UI node was built from: (document, node index).
    sources: FastMap<NodeId, (Arc<Document>, u32)>,
    /// With source positions: the text of markup that has no file, by
    /// document, so that an editor can change it and write it out. Equal
    /// texts (the parts of a widget, built many times) are kept once.
    texts: FastMap<u64, Arc<str>>,
    text_pool: FastMap<u64, Arc<str>>,
    edits: Vec<StyleEdit>,
    next_edit: u32,
    /// Grows whenever the style index is made again (sheets or edits changed).
    pub(crate) style_version: u64,
    /// Widgets made of nodes that describe their parts (parts.rs).
    pub(crate) hosts: std::cell::RefCell<crate::regions::Hosts>,
}

/// Where a node came from in markup ([`Ui::node_source`]).
#[derive(Clone, Debug, PartialEq)]
pub struct NodeSource {
    /// The asset file. `None`: markup given as text in code.
    pub file: Option<String>,
    pub line: u32,
    pub column: u32,
    /// The element's bytes in the file.
    pub span: Option<NodeSpan>,
    /// The attributes as written: name, position, bytes.
    pub attrs: Vec<(String, Pos, Option<AttrSpan>)>,
    /// A number for the parse the node came from. Nodes of one load share
    /// it; a file that was loaded again has a new one, so a tool knows
    /// which text the spans count in.
    pub doc: u64,
}

/// What a style edit changes: a rule of a stylesheet, or the node itself
/// (what `style="..."` and `Ui::set` give it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StyleTarget {
    /// A rule, named by what stays the same when its file is loaded again:
    /// the sheet, the selector text, the `@media` condition, and which of
    /// the rules with that selector and condition it is (0 = the first).
    Rule { sheet: String, selectors: String, media: Option<String>, nth: u32 },
    Node(NodeId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditChange {
    /// Give the property this value (change it, or add it). A property
    /// that was switched off is on again.
    Set { value: String, important: bool },
    /// Switch the property's declarations off, as an inspector's checkbox
    /// does. A value given before is kept for [`EditChange::Enable`].
    Disable,
    /// Switch the property on again.
    Enable,
}

/// One live style edit ([`Ui::edit_style`]): what was done to one
/// property of one target.
#[derive(Clone, Debug, PartialEq)]
pub struct StyleEdit {
    pub id: u32,
    pub target: StyleTarget,
    /// The property name.
    pub name: String,
    /// The value given, and whether it is `!important`. `None`: the
    /// property keeps the value it had (it was only switched off).
    pub value: Option<(String, bool)>,
    /// The property is switched off.
    pub disabled: bool,
    /// A node's value before its first edit (`None`: it was not set).
    previous: Option<Value>,
}

/// What a declaration does for the node it was asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclState {
    /// It gives the property its value.
    Active,
    /// Another declaration wins.
    Overridden,
    /// Switched off by a style edit.
    Disabled,
}

/// One declaration of a rule or of a node, as tools show it.
#[derive(Clone, Debug, PartialEq)]
pub struct StyleDecl {
    pub name: String,
    pub value: String,
    pub important: bool,
    pub state: DeclState,
    /// The style edit that changed, added or disabled it.
    pub edit: Option<u32>,
    /// The value in the sheet, when an edit changed it.
    pub original: Option<String>,
    pub line: u32,
    pub column: u32,
    pub span: Option<DeclSpan>,
}

/// One rule that matches a node (or the node's own values: `sheet` is
/// empty and `selectors` is `element.style`).
#[derive(Clone, Debug, PartialEq)]
pub struct StyleRule {
    pub target: StyleTarget,
    /// The stylesheet's name and the rule's index in it.
    pub sheet: String,
    pub index: usize,
    pub selectors: String,
    pub media: Option<String>,
    /// The file the rule came from, when source positions are kept.
    pub file: Option<String>,
    /// Which of the rules of its file it is (0 = the first), for tools
    /// that find the rule again in the file's text.
    pub file_rule: Option<u32>,
    pub line: u32,
    pub column: u32,
    pub span: Option<RuleSpan>,
    pub declarations: Vec<StyleDecl>,
}

/// The styles of one node ([`Ui::matched_styles`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MatchedStyles {
    /// The node's own values (they win over all rules).
    pub own: Option<StyleRule>,
    /// The matching rules in cascade order, the weakest first.
    pub rules: Vec<StyleRule>,
    /// For each ancestor, nearest first: the rules (and own values) that
    /// give the node inherited properties or CSS variables.
    pub inherited: Vec<(NodeId, Vec<StyleRule>)>,
}

/// The selector list and `@media` condition of a rule as text: what names
/// the rule in a [`StyleTarget`].
fn rule_key(rule: &Rule) -> (String, Option<String>) {
    let selectors: Vec<String> = rule.selectors.iter().map(|s| s.to_string()).collect();
    (selectors.join(", "), rule.media.as_ref().map(|m| m.to_string()))
}

/// Which rule of its own file rule `index` of a sheet is: the rules of
/// the same file that come before it in the sheet are counted.
fn file_rule(spans: &rf_markup::SheetSpans, index: usize) -> Option<u32> {
    let file = spans.file_of(index)?;
    let mut before = 0;
    for (k, (start, name)) in spans.files.iter().enumerate() {
        let end = spans.files.get(k + 1).map_or(usize::MAX, |f| f.0 as usize);
        if name == file {
            before += index.min(end).saturating_sub(*start as usize);
        }
    }
    Some(before as u32)
}

/// The index of the rule a target names.
fn find_rule(sheet: &Stylesheet, selectors: &str, media: &Option<String>, nth: u32) -> Option<usize> {
    let hit = |r: &&Rule| {
        let (s, m) = rule_key(r);
        s == selectors && m == *media
    };
    sheet.rules.iter().enumerate().filter(|(_, r)| hit(r)).nth(nth as usize).map(|(i, _)| i)
}

/// A value as CSS text: like `Ui::format_value`, with strings unquoted.
fn css_text(ui: &Ui, v: &Value) -> String {
    match v {
        // a longhand that waits for its shorthand with var(): the value as written
        Value::String(s) if rf_markup::pending_parts(s).is_some() => rf_markup::pending_parts(s).map_or_else(String::new, |(_, v)| v.to_string()),
        Value::String(s) => s.to_string(),
        v => fmt_value(&ui.ctx, v),
    }
}

/// A shorthand with `var()` is stored as its longhands that each hold the
/// whole shorthand. Show it as DevTools does: one declaration with the
/// shorthand's name and its text as written (at the place of the first
/// longhand).
fn collapse_pending(decls: &mut Vec<StyleDecl>) {
    let mut seen: Vec<(String, String)> = Vec::new();
    decls.retain_mut(|d| {
        let Some((short, text)) = rf_markup::pending_parts(&d.value).map(|(s, t)| (s.to_string(), t.to_string())) else { return true };
        if seen.iter().any(|(s, t)| *s == short && *t == text) {
            return false;
        }
        seen.push((short.clone(), text.clone()));
        (d.name, d.value) = (short, text);
        true
    });
}

/// The categories of the properties that CSS sets (the others are
/// attributes: ids, events, behaviour). Tools list the two apart.
pub const STYLE_CATEGORIES: [&str; 7] = ["Layout", "Flex", "Grid", "Appearance", "Text", "Animation", "Scrolling"];

impl Ui {
    // ---- the mode ------------------------------------------------------------------

    /// How the app runs: release, debug or editor. At the start it is the
    /// environment variable `RF_MODE`, else debug in a debug build and
    /// release in a release build. Styles ask with `@media (renderfi-mode:
    /// debug)`, markup with the `debug-only` and `editor-only` attributes,
    /// native widgets with `WidgetCx::mode`.
    pub fn mode(&self) -> Mode {
        self.ctx.mode()
    }

    /// True in debug and editor mode ([`Mode::is_debug`]).
    pub fn is_debug(&self) -> bool {
        self.ctx.mode().is_debug()
    }

    /// True in editor mode.
    pub fn is_editor(&self) -> bool {
        self.ctx.mode().is_editor()
    }

    /// Set the mode. Do it before loading markup: `debug-only` and
    /// `editor-only` elements are left out while loading, and are not made
    /// later. Styles follow at once.
    pub fn set_mode(&mut self, mode: Mode) {
        if mode != self.ctx.mode() {
            self.ctx.set_mode(mode);
            self.rebuild_style_index();
            self.frame.invalidate(); // native widgets may draw another picture
        }
    }

    // ---- source positions ----------------------------------------------------------

    /// True when the markup and CSS parsers keep source positions (files
    /// and byte spans): in debug and editor mode, or when asked for.
    /// Never without the `inspect` feature: then no node has a source.
    pub fn source_positions(&self) -> bool {
        cfg!(feature = "inspect") && self.tools.positions.unwrap_or(self.ctx.mode().is_debug())
    }

    /// Keep source positions or not, whatever the mode. It counts for
    /// markup and stylesheets loaded afterwards.
    pub fn set_source_positions(&mut self, on: bool) {
        self.tools.positions = Some(on);
        if !on {
            self.tools.sources = FastMap::default();
            (self.tools.texts, self.tools.text_pool) = Default::default();
        }
    }

    /// How markup and CSS are parsed now.
    pub(crate) fn parse_options(&self) -> ParseOptions {
        ParseOptions { spans: self.source_positions(), html: self.html_preset(), bindings: self.html_bindings(), values: Some(crate::custom::fits), defer_flow: false }
    }

    /// How markup is parsed now: as [`Ui::parse_options`], and the spaces
    /// around elements that can be components with no node wait
    /// (`rf_markup::finish_flow`, when the components are in place).
    pub(crate) fn markup_options(&self) -> ParseOptions {
        ParseOptions { defer_flow: true, ..self.parse_options() }
    }

    /// Remember that `node` was built from node `i` of `doc`.
    pub(crate) fn note_source(&mut self, node: NodeId, doc: &Arc<Document>, i: usize) {
        if doc.spans.is_some() {
            self.tools.sources.insert(node, (doc.clone(), i as u32));
        }
    }

    /// Forget the sources of destroyed nodes, once they are many.
    pub(crate) fn prune_sources(&mut self) {
        let sources = &mut self.tools.sources;
        if sources.len() > 2 * self.ctx.tree().len() + 256 {
            sources.retain(|n, _| self.ctx.node(*n).is_some());
            if !self.tools.texts.is_empty() {
                let live: rf_util::FastSet<u64> = sources.values().map(|(d, _)| Arc::as_ptr(d) as u64).collect();
                self.tools.texts.retain(|d, _| live.contains(d));
                self.tools.text_pool.retain(|_, t| Arc::strong_count(t) > 1);
            }
        }
    }

    /// Where `node` came from in markup: file, line, column and byte spans.
    /// `None` for nodes made in code, and when source positions are not
    /// kept ([`Ui::source_positions`]).
    pub fn node_source(&self, node: NodeId) -> Option<NodeSource> {
        let (doc, i) = self.tools.sources.get(&node)?;
        let i = *i as usize;
        let m = doc.nodes.get(i)?;
        let spans = doc.spans.as_ref()?;
        let attr_spans = spans.attrs_of(i);
        let attrs = match &m.kind {
            NodeKind::Element { attrs, .. } => attrs.iter().enumerate().map(|(k, a)| (a.name.clone(), a.pos, attr_spans.get(k).copied())).collect(),
            NodeKind::Text(_) => Vec::new(),
        };
        Some(NodeSource { file: doc.file_of(i).map(str::to_string), line: m.pos.line, column: m.pos.col, span: spans.nodes.get(i).copied(), attrs, doc: Arc::as_ptr(doc) as u64 })
    }

    /// With source positions: keep the text of markup that has no file.
    pub(crate) fn note_markup_text(&mut self, doc: &Arc<Document>, src: &str, file: Option<&str>) {
        if file.is_none() && doc.spans.is_some() {
            use std::hash::{Hash, Hasher};
            let mut h = rf_util::FastHasher::default();
            src.hash(&mut h);
            let text = self.tools.text_pool.entry(h.finish()).or_insert_with(|| Arc::from(src));
            // (two texts with one hash: the newer one is kept on its own)
            let text = if **text == *src { text.clone() } else { Arc::from(src) };
            self.tools.texts.insert(Arc::as_ptr(doc) as u64, text);
        }
    }

    /// The text of the markup `node` came from, when the markup was given
    /// as text in code (no file) while source positions were kept (debug
    /// and editor mode). The spans of [`Ui::node_source`] count in it.
    pub fn markup_text(&self, node: NodeId) -> Option<Arc<str>> {
        let (doc, _) = self.tools.sources.get(&node)?;
        self.tools.texts.get(&(Arc::as_ptr(doc) as u64)).cloned()
    }

    // ---- matched styles ------------------------------------------------------------

    /// Grows whenever the stylesheets or the live style edits change. Tools
    /// compare it to know when to ask for the styles again.
    pub fn style_version(&self) -> u64 {
        self.tools.style_version
    }

    /// The names of the properties of `node` that CSS sets (not ids,
    /// events and other attributes), in the type's order.
    pub fn style_properties(&self, node: NodeId) -> Vec<Arc<str>> {
        let Some(t) = self.ctx.type_info(node) else { return Vec::new() };
        t.props.iter().filter(|p| self.is_style_prop(p)).filter_map(|p| self.ctx.atom_name(p.name)).collect()
    }

    fn is_style_prop(&self, p: &rf_core::PropertyInfo) -> bool {
        self.ctx.atom_name(p.category).is_some_and(|c| STYLE_CATEGORIES.contains(&&*c))
    }

    /// Every style property of `node` with its computed value as text
    /// ([`Ui::computed`]), in the type's order.
    pub fn computed_style(&self, node: NodeId) -> Vec<(Arc<str>, String)> {
        self.style_properties(node).into_iter().filter_map(|name| Some((name.clone(), css_text(self, &self.computed(node, &name)?)))).collect()
    }

    /// The files the stylesheets were put together from, in cascade
    /// order, each once. Needs source positions.
    pub fn stylesheet_files(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, sheet) in &self.sheets {
            for (_, file) in sheet.spans.as_ref().map_or(&[][..], |sp| &sp.files) {
                if !file.is_empty() && !out.contains(file) {
                    out.push(file.clone());
                }
            }
        }
        out
    }

    /// The rule at `index` of stylesheet `sheet` as a target for style edits.
    pub fn rule_target(&self, sheet: &str, index: usize) -> Option<StyleTarget> {
        let (_, s) = self.sheets.iter().find(|(n, _)| n == sheet)?;
        let (selectors, media) = rule_key(s.rules.get(index)?);
        let nth = s.rules[..index].iter().filter(|r| rule_key(r) == (selectors.clone(), media.clone())).count() as u32;
        Some(StyleTarget::Rule { sheet: sheet.to_string(), selectors, media, nth })
    }

    /// One rule as tools show it: its declarations with the live edits
    /// laid over them. `keep` says which properties to list.
    pub(crate) fn style_rule(&self, sheet: usize, index: usize, keep: &dyn Fn(&str) -> bool) -> Option<StyleRule> {
        let (name, s) = self.sheets.get(sheet)?;
        let rule = s.rules.get(index)?;
        let target = self.rule_target(name, index)?;
        let spans = s.spans.as_deref();
        let decl_spans = spans.map_or(&[][..], |sp| sp.decls_of(index));
        let mut declarations: Vec<StyleDecl> = rule
            .declarations
            .iter()
            .enumerate()
            .map(|(k, d)| StyleDecl { name: d.name.clone(), value: d.value.clone(), important: d.important, state: DeclState::Active, edit: None, original: None, line: d.pos.line, column: d.pos.col, span: decl_spans.get(k).copied() })
            .collect();
        collapse_pending(&mut declarations);
        self.lay_edits(&target, &mut declarations);
        declarations.retain(|d| keep(&d.name));
        let (selectors, media) = rule_key(rule);
        // a file of the sheet's own parts, else the file its text was read
        // from (`set_stylesheet_from`: one file, so the index is the rule's)
        let (file, file_rule) = match spans.and_then(|sp| sp.file_of(index)) {
            Some(f) => (Some(f.to_string()), spans.and_then(|sp| file_rule(sp, index))),
            None => match self.sheet_file(name) {
                Some(f) => (Some(f.to_string()), spans.is_none_or(|sp| sp.files.is_empty()).then_some(index as u32)),
                None => (None, None),
            },
        };
        Some(StyleRule {
            target,
            sheet: name.clone(),
            index,
            selectors,
            media,
            file,
            file_rule,
            line: rule.pos.line,
            column: rule.pos.col,
            span: spans.and_then(|sp| sp.rules.get(index)).copied().filter(|r| !r.rule.is_empty()),
            declarations,
        })
    }

    /// Show the edits of `target` in its declarations: changed values,
    /// disabled ones, and added ones at the end.
    fn lay_edits(&self, target: &StyleTarget, decls: &mut Vec<StyleDecl>) {
        for e in self.tools.edits.iter().filter(|e| e.target == *target) {
            let state = if e.disabled { DeclState::Disabled } else { DeclState::Active };
            let mut found = false;
            for d in decls.iter_mut().filter(|d| d.name == e.name) {
                found = true;
                (d.edit, d.state) = (Some(e.id), state);
                if let Some((value, important)) = &e.value {
                    if *value != d.value {
                        d.original = Some(std::mem::replace(&mut d.value, value.clone()));
                    }
                    d.important = *important;
                }
            }
            if let (false, Some((value, important))) = (found, &e.value) {
                decls.push(StyleDecl { name: e.name.clone(), value: value.clone(), important: *important, state, edit: Some(e.id), original: None, line: 0, column: 0, span: None });
            }
        }
    }

    /// The node's own values as a rule (`element.style`). Values a style
    /// edit switched off are listed as disabled.
    fn own_style(&self, node: NodeId, keep: &dyn Fn(&str) -> bool) -> Option<StyleRule> {
        let n = self.ctx.node(node)?;
        let info = self.ctx.type_info(node)?;
        let target = StyleTarget::Node(node);
        let edit_of = |name: &str| self.tools.edits.iter().find(|e| e.target == target && e.name == name);
        let mut declarations = Vec::new();
        for (atom, value) in &n.props {
            let Some(p) = info.property(*atom).filter(|p| self.is_style_prop(p)) else { continue };
            let Some(name) = self.ctx.atom_name(p.name) else { continue };
            let edit = edit_of(&name);
            let original = edit.and_then(|e| e.previous.as_ref()).map(|v| css_text(self, v)).filter(|o| *o != css_text(self, value));
            declarations.push(StyleDecl { name: name.to_string(), value: css_text(self, value), important: false, state: DeclState::Active, edit: edit.map(|e| e.id), original, line: 0, column: 0, span: None });
        }
        // an edited value that is not set on the node is listed from the
        // edit: it is switched off, or the app took the value away again
        let unlisted: Vec<&StyleEdit> = self.tools.edits.iter().filter(|e| e.target == target && !declarations.iter().any(|d| d.name == e.name)).collect();
        for e in unlisted {
            let was = e.previous.as_ref().map(|v| css_text(self, v));
            let value = e.value.as_ref().map(|v| v.0.clone()).or_else(|| was.clone()).unwrap_or_default();
            let original = was.filter(|w| *w != value && e.value.is_some());
            let state = if e.disabled { DeclState::Disabled } else { DeclState::Active };
            declarations.push(StyleDecl { name: e.name.clone(), value, important: false, state, edit: Some(e.id), original, line: 0, column: 0, span: None });
        }
        collapse_pending(&mut declarations);
        declarations.retain(|d| keep(&d.name));
        let source = self.node_source(node);
        let (line, column) = source.as_ref().map_or((0, 0), |s| (s.line, s.column));
        Some(StyleRule { target, sheet: String::new(), index: 0, selectors: "element.style".into(), media: None, file: source.and_then(|s| s.file), file_rule: None, line, column, span: None, declarations })
    }

    /// The rules that match `node`, weakest first, with only the
    /// properties `keep` lets through.
    fn rules_of(&self, node: NodeId, keep: &dyn Fn(&str) -> bool) -> Vec<StyleRule> {
        // (a sheet changed and the index is still the old one: its rule
        // numbers are not the ones of the sheets. The next update has them.)
        let Some(index) = self.style_index.as_ref().filter(|_| !self.styles_stale) else { return Vec::new() };
        let tables = self.frame.names(&self.ctx);
        let (types, names) = (&tables.types, &tables.atoms);
        let el = El { ctx: &self.ctx, id: node, env: &ElEnv { type_names: types, atom_names: names, states: &self.input.states, containers: &self.frame.containers, vars: &self.frame.vars, generated: self.frame.generated, starting: rf_core::NodeId::NULL, names: None } };
        index.matched_rules(el, self.viewport).iter().filter_map(|m| self.style_rule(m.sheet as usize, m.rule as usize, keep)).collect()
    }

    /// The styles of `node` as an inspector shows them: its own values,
    /// the matching rules in cascade order (the weakest first), and what
    /// it inherits. Every declaration says whether it is the one in use,
    /// overridden, or switched off by a live edit; with source positions
    /// it has its file, line and byte span.
    pub fn matched_styles(&self, node: NodeId) -> MatchedStyles {
        if self.ctx.node(node).is_none() {
            return MatchedStyles::default();
        }
        let all = |_: &str| true;
        let mut own = self.own_style(node, &all);
        let mut rules = self.rules_of(node, &all);
        // the winners: the node's own value, else the last `!important`
        // declaration, else the last one (later rules are stronger)
        let mut taken: Vec<String> = Vec::new();
        let claim = |decls: &mut [StyleDecl], taken: &mut Vec<String>, important: Option<bool>| {
            for d in decls.iter_mut().rev().filter(|d| d.state == DeclState::Active && important.is_none_or(|i| i == d.important)) {
                if taken.contains(&d.name) {
                    d.state = DeclState::Overridden;
                } else {
                    taken.push(d.name.clone());
                }
            }
        };
        if let Some(own) = &mut own {
            claim(&mut own.declarations, &mut taken, None);
        }
        for important in [true, false] {
            for rule in rules.iter_mut().rev() {
                claim(&mut rule.declarations, &mut taken, Some(important));
            }
        }
        // inherited: properties that inherit, and CSS variables
        let info = self.ctx.type_info(node).cloned();
        let inherits = |name: &str| name.starts_with("--") || self.ctx.lookup_atom(name).and_then(|a| info.as_ref()?.property(a).map(|p| p.flags & flags::INHERITED != 0)).unwrap_or(false);
        let mut inherited = Vec::new();
        let mut cur = self.ctx.node(node).and_then(|n| n.parent);
        while let Some(p) = cur {
            let mut own = self.own_style(p, &inherits);
            let mut list = self.rules_of(p, &inherits);
            if let Some(own) = &mut own {
                claim(&mut own.declarations, &mut taken, None);
            }
            for important in [true, false] {
                for rule in list.iter_mut().rev() {
                    claim(&mut rule.declarations, &mut taken, Some(important));
                }
            }
            list.extend(own);
            list.retain(|r| !r.declarations.is_empty());
            if !list.is_empty() {
                inherited.push((p, list));
            }
            cur = self.ctx.node(p).and_then(|n| n.parent);
        }
        MatchedStyles { own, rules, inherited }
    }

    // ---- live style edits ----------------------------------------------------------

    /// The live style edits, oldest first.
    pub fn style_edits(&self) -> &[StyleEdit] {
        &self.tools.edits
    }

    /// Lay the rule edits over `sheets` (copies of `self.sheets`, in order).
    /// True when a tool edited a rule of a sheet (not only a node's own values).
    pub(crate) fn has_rule_edits(&self) -> bool {
        self.tools.edits.iter().any(|e| matches!(e.target, StyleTarget::Rule { .. }))
    }

    pub(crate) fn apply_style_edits(&self, sheets: &mut [Stylesheet]) {
        for e in &self.tools.edits {
            let StyleTarget::Rule { sheet, selectors, media, nth } = &e.target else { continue };
            let Some(s) = self.sheets.iter().position(|(n, _)| n == sheet) else { continue };
            let Some(r) = find_rule(&sheets[s], selectors, media, *nth) else { continue };
            let decls = &mut sheets[s].rules[r].declarations;
            match &e.value {
                _ if e.disabled => decls.retain(|d| d.name != e.name),
                Some((value, important)) => match decls.iter_mut().rev().find(|d| d.name == e.name) {
                    Some(d) => (d.value, d.important) = (value.clone(), *important),
                    None => decls.push(Declaration { name: e.name.clone(), value: value.clone(), important: *important, pos: Pos::default() }),
                },
                None => {}
            }
        }
    }

    /// The style index again after an edit of a rule, and a restyle of only
    /// the nodes the rule's selectors match (with what is below them).
    fn restyle_rule(&mut self, target: &StyleTarget) {
        self.index_styles();
        match target {
            StyleTarget::Rule { selectors, .. } => match self.select(selectors) {
                Ok(nodes) => self.frame.invalidate_style_of(&nodes),
                Err(_) => self.frame.invalidate_style(),
            },
            StyleTarget::Node(_) => {}
        }
    }

    /// Change a style while the app runs: set a property of a rule or of a
    /// node (changing or adding it), or switch a property off and on. The
    /// app shows it at the next frame; only the nodes the rule matches are
    /// styled again. The stylesheets keep what was loaded: the edit is kept
    /// in a list ([`Ui::style_edits`]) that is laid over them, also after a
    /// hot reload of the file. There is one edit per property of a target:
    /// a second change goes into the same edit. Returns the edit's id (an
    /// edit that changes nothing any more, a property switched on again
    /// with its own value, is taken off the list).
    ///
    /// Errors: an unknown property, a value the property cannot take, a
    /// rule or node that does not exist.
    pub fn edit_style(&mut self, target: &StyleTarget, name: &str, change: EditChange) -> Result<u32, Error> {
        let name = name.trim();
        let custom = name.starts_with("--");
        let atom = self.ctx.lookup_atom(name);
        if !custom && atom.is_none() {
            return Err(self.unknown_style_property(name));
        }
        let old = self.tools.edits.iter().position(|e| e.target == *target && e.name == name);
        // the edit as it is after this change
        let mut edit = match old {
            Some(i) => self.tools.edits[i].clone(),
            None => StyleEdit { id: 0, target: target.clone(), name: name.to_string(), value: None, disabled: false, previous: None },
        };
        match &change {
            EditChange::Set { value, important } => (edit.value, edit.disabled) = (Some((value.clone(), *important)), false),
            EditChange::Disable => edit.disabled = true,
            EditChange::Enable => edit.disabled = false,
        }
        match target {
            StyleTarget::Rule { sheet, selectors, media, nth } => {
                let s = self.sheets.iter().find(|(n, _)| n == sheet).ok_or(Error::InvalidArgument("no stylesheet with that name"))?;
                find_rule(&s.1, selectors, media, *nth).ok_or(Error::InvalidArgument("no such rule in the stylesheet"))?;
                // a value with no var() must fit the property on a node the rule matches
                if let (EditChange::Set { value, .. }, Some(atom), false) = (&change, atom, value_has_var(&change)) {
                    for node in self.select(selectors).unwrap_or_default() {
                        match self.ctx.convert(node, atom, &Value::from(value.as_str())) {
                            Err(Error::UnknownProperty { .. }) => continue, // the rule also matches other types
                            Err(e) => return Err(e),
                            Ok(_) => break,
                        }
                    }
                }
            }
            StyleTarget::Node(node) => {
                let atom = atom.ok_or(Error::InvalidArgument("a node has no CSS variables of its own; set them in a rule"))?;
                if old.is_none() {
                    edit.previous = self.ctx.get_set(*node, atom).cloned();
                }
                // what the node has now: nothing while switched off, else the given value, else what it had
                let now = match (&edit.value, edit.disabled) {
                    (_, true) => Value::Null,
                    (Some((value, _)), false) => Value::from(value.as_str()),
                    (None, false) => edit.previous.clone().unwrap_or(Value::Null),
                };
                self.ctx.set(*node, atom, now)?;
            }
        }
        let id = match old {
            // on again with its own value: the edit changes nothing any more
            Some(i) if edit.value.is_none() && !edit.disabled => self.tools.edits.remove(i).id,
            Some(i) => {
                self.tools.edits[i] = edit;
                self.tools.edits[i].id
            }
            None if edit.value.is_none() && !edit.disabled => 0,
            None => {
                self.tools.next_edit += 1;
                edit.id = self.tools.next_edit;
                self.tools.edits.push(edit);
                self.tools.next_edit
            }
        };
        self.restyle_rule(target);
        Ok(id)
    }

    /// Take a style edit back. False when there is no edit with that id.
    pub fn revert_style_edit(&mut self, id: u32) -> bool {
        let Some(i) = self.tools.edits.iter().position(|e| e.id == id) else { return false };
        let e = self.tools.edits.remove(i);
        if let StyleTarget::Node(node) = e.target {
            let _ = self.ctx.set(node, e.name.as_str(), e.previous.unwrap_or(Value::Null));
        }
        self.restyle_rule(&e.target);
        true
    }

    /// Take all style edits back, and remove the rules tools added.
    pub fn revert_style_edits(&mut self) {
        for e in std::mem::take(&mut self.tools.edits) {
            if let StyleTarget::Node(node) = e.target {
                let _ = self.ctx.set(node, e.name.as_str(), e.previous.unwrap_or(Value::Null));
            }
        }
        if self.sheets.iter().any(|(n, _)| n == TOOL_SHEET) {
            self.remove_stylesheet(TOOL_SHEET);
        } else {
            self.rebuild_style_index();
        }
        // (a tool reads the rules next: they are the new ones at once)
        self.sync_styles();
    }

    /// Add an empty rule with these selectors as the last rule of the
    /// cascade (in the stylesheet [`TOOL_SHEET`]), and return it as a
    /// target: give it declarations with [`Ui::edit_style`].
    pub fn add_style_rule(&mut self, selectors: &str) -> Result<StyleTarget, Diagnostic> {
        let parsed = rf_markup::parse_selectors(selectors)?;
        let mut sheet = self.sheets.iter().find(|(n, _)| n == TOOL_SHEET).map(|(_, s)| (**s).clone()).unwrap_or_default();
        sheet.rules.push(Rule { selectors: parsed, ..Rule::default() });
        let index = sheet.rules.len() - 1;
        // (the tool sheet stays the last one: it is made when first used)
        self.sheets.retain(|(n, _)| n != TOOL_SHEET);
        self.sheets.push((TOOL_SHEET.to_string(), Arc::new(sheet)));
        self.index_styles();
        Ok(self.rule_target(TOOL_SHEET, index).expect("the rule was just added"))
    }

    /// The declarations of one target with the live edits laid over them
    /// (no declaration is marked overridden: that depends on a node, see
    /// [`Ui::matched_styles`]). `None`: no such rule or node.
    pub fn style_of(&self, target: &StyleTarget) -> Option<StyleRule> {
        let all = |_: &str| true;
        match target {
            StyleTarget::Rule { sheet, selectors, media, nth } => {
                let s = self.sheets.iter().position(|(n, _)| n == sheet)?;
                self.style_rule(s, find_rule(&self.sheets[s].1, selectors, media, *nth)?, &all)
            }
            StyleTarget::Node(node) => self.own_style(*node, &all),
        }
    }

    /// The live style edits as a diff in CSS form, for people and for
    /// tools that write the changes into files: per changed rule a comment
    /// with its file and line, then the rule with `-` lines for what was
    /// there and `+` lines for what is there now.
    pub fn style_edits_diff(&self) -> String {
        let mut out = String::new();
        let mut targets: Vec<&StyleTarget> = Vec::new();
        for e in &self.tools.edits {
            if !targets.contains(&&e.target) {
                targets.push(&e.target);
            }
        }
        for target in targets {
            let Some(rule) = self.style_of(target) else { continue };
            let place = match (&rule.file, rule.line) {
                (Some(f), line) => format!("{f}:{line}"),
                (None, 0) => rule.sheet.clone(),
                (None, line) if rule.sheet.is_empty() => format!("markup:{line}"),
                (None, line) => format!("{}:{line}", rule.sheet),
            };
            let selectors = match target {
                StyleTarget::Node(node) => format!("element.style /* {} */", self.describe(*node)),
                StyleTarget::Rule { .. } => rule.selectors.clone(),
            };
            let _ = writeln!(out, "/* {place} */");
            let indent = if let Some(m) = &rule.media {
                let _ = writeln!(out, "@media {m} {{");
                "  "
            } else {
                ""
            };
            let _ = writeln!(out, "{indent}{selectors} {{");
            for d in rule.declarations.iter().filter(|d| d.edit.is_some()) {
                let important = if d.important { " !important" } else { "" };
                let line = |sign: char, value: &str| format!("{sign}{indent}  {}: {value}{important};\n", d.name);
                match (d.state, &d.original) {
                    (DeclState::Disabled, _) => out.push_str(&line('-', &d.value)),
                    (_, Some(original)) => {
                        out.push_str(&line('-', original));
                        out.push_str(&line('+', &d.value));
                    }
                    (_, None) => out.push_str(&line('+', &d.value)),
                }
            }
            let _ = writeln!(out, "{indent}}}");
            if rule.media.is_some() {
                out.push_str("}\n");
            }
        }
        out
    }

    /// A node as a short selector: `text#title.big`.
    pub fn describe(&self, node: NodeId) -> String {
        let Some(n) = self.ctx.node(node) else { return String::new() };
        let mut out = self.ctx.registry().get(n.ty).and_then(|t| self.ctx.atom_name(t.name)).map(|s| s.to_string()).unwrap_or_default();
        if let Some(Value::String(id)) = n.get_set(crate::atoms::ID) {
            let _ = write!(out, "#{id}");
        }
        if let Some(Value::String(c)) = n.get_set(crate::atoms::CLASS) {
            for c in c.split_whitespace() {
                let _ = write!(out, ".{c}");
            }
        }
        out
    }

    // ---- what wins over a property ---------------------------------------------------

    /// The language key that wins over property `name` of `node`: a text
    /// property (`text`, `label`, `title`, `tooltip`, `placeholder`...)
    /// has a sister property `<name>-key`, and while that key is set and
    /// the active language has it, the language's text is what shows. A
    /// change of `name` is then not seen. Returns the key property's name,
    /// the key, and the text that shows. `None`: `name` itself counts.
    pub fn shadowed_by(&self, node: NodeId, name: &str) -> Option<(String, String, String)> {
        let key_prop = format!("{name}-key");
        let atom = self.ctx.lookup_atom(&key_prop)?;
        self.ctx.type_info(node)?.property(atom)?;
        let key = self.ctx.get_set(node, atom).and_then(Value::as_str).filter(|k| !k.is_empty())?;
        let shown = self.translate(key)?;
        Some((key_prop, key.to_string(), shown.to_string()))
    }

    // ---- highlight, box model, picking -----------------------------------------------

    /// Mark a node in the app's picture as an inspector does: its margin,
    /// border, padding and content areas in four colors, a label with its
    /// type, classes and size, and for a flex or grid container the
    /// outlines of its items. `None` takes the mark away. It is part of
    /// the frame (and of screenshots) and costs nothing while unset.
    pub fn set_highlight(&mut self, highlight: Option<Highlight>) {
        if self.highlight() != highlight {
            self.frame.highlight = highlight.map(|h| DebugOverlay { node: Some(h.node), font_set: self.font_set, fonts: Some(self.fonts.clone()), look: Some(h), label: None });
            self.frame.repaint();
        }
    }

    /// Mark more nodes with an outline in green, beside the highlight: the
    /// nodes that read a signal the inspector shows. The outlines follow
    /// the layout. An empty list takes them away.
    pub fn set_highlight_nodes(&mut self, nodes: Vec<NodeId>) {
        if self.frame.highlight_nodes != nodes {
            self.frame.highlight_nodes = nodes;
            self.frame.repaint();
        }
    }

    /// The nodes set with [`Ui::set_highlight_nodes`].
    pub fn highlight_nodes(&self) -> &[NodeId] {
        &self.frame.highlight_nodes
    }

    /// Shapes over the app's picture, for a tool that draws its own
    /// handles and guides (the layout editor). They are part of the frame
    /// and of screenshots; an empty list costs nothing.
    pub fn set_marks(&mut self, marks: Vec<Mark>) {
        if self.frame.marks != marks {
            if self.frame.marks_fonts.is_none() && !marks.is_empty() {
                self.frame.marks_fonts = self.font_set.map(|set| (set, self.fonts.clone()));
            }
            self.frame.marks = marks;
            self.frame.repaint();
        }
    }

    /// The shapes set with [`Ui::set_marks`].
    pub fn marks(&self) -> &[Mark] {
        &self.frame.marks
    }

    /// Draw the next frame even if nothing changed. For tools that drew
    /// the UI somewhere else (a screenshot through the CPU renderer): the
    /// window's picture may be older than the UI thinks.
    pub fn request_redraw(&mut self) {
        self.rendered = None;
    }

    /// The highlight set with [`Ui::set_highlight`].
    pub fn highlight(&self) -> Option<Highlight> {
        self.frame.highlight.as_ref().and_then(|d| d.look)
    }

    /// The margin, border, padding and content boxes of a node where they
    /// are on screen (scrolling and transforms applied), from the last
    /// update. `None` for a node that is not laid out.
    pub fn box_model(&self, node: NodeId) -> Option<BoxModel> {
        self.frame.box_model(&self.ctx, &self.input.scroll, node)
    }

    /// The topmost node at a point of the window, also a node that takes
    /// no pointer input (`pointer-events: none`, disabled): what an
    /// inspector's pick mode selects. [`Ui::hit_test`] is what a click hits.
    pub fn node_at(&self, x: f32, y: f32) -> Option<NodeId> {
        self.frame.pick(&self.ctx, &self.input.scroll, x, y)
    }
}

/// True when the value of a `Set` has a `var(` in it (it cannot be checked
/// without the variables of a node).
fn value_has_var(change: &EditChange) -> bool {
    matches!(change, EditChange::Set { value, .. } if value.to_ascii_lowercase().contains("var("))
}

#[cfg(test)]
impl Ui {
    /// Nothing is kept for tools: no node sources, no spans in the sheets.
    pub(crate) fn tools_are_empty(&self) -> bool {
        self.tools.sources.is_empty() && self.tools.texts.is_empty() && self.tools.edits.is_empty() && self.sheets.iter().all(|(_, s)| s.spans.is_none())
    }
}

impl Ui {
    /// The error for a style property name that no type has. It names
    /// the closest property of any type.
    #[cold]
    fn unknown_style_property(&self, name: &str) -> Error {
        let r = self.ctx.registry();
        let mut names: Vec<Arc<str>> = r.ids().filter_map(|t| r.get(t)).flat_map(|t| t.props.iter().filter_map(|p| self.ctx.atom_name(p.name))).collect();
        rf_util::sort::sort(&mut names);
        names.dedup();
        Error::unknown_property("", name, names.iter().map(|n| &**n))
    }
}
