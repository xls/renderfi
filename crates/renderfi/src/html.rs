//! The HTML preset: the element names of HTML as node types, with a
//! stylesheet like the one browsers have built in. Opt-in
//! ([`Ui::use_html_preset`], or `<link rel="preset" href="html">` in
//! markup); without it none of this runs.
//!
//! How HTML maps onto the engine:
//! - Block containers (`div`, `section`, `li`, `td` ...) are boxes with
//!   `display: block`. Text and inline elements written straight inside
//!   one become a text node (as browsers make anonymous boxes).
//! - `p`, `h1` to `h6`, `a`, `label`, `button` and `pre` are text nodes;
//!   `strong`, `em`, `u` ... are rich text spans. Spans do not nest in the
//!   tree: a span inside a span becomes a span beside it that carries the
//!   look of the outer one.
//! - Tables are grids: a `table` is one grid; its row groups and rows
//!   have `display: contents`, so the cells are the grid's items. The
//!   preset gives every cell its place (`grid-row`, `grid-column`) from
//!   `colspan` and `rowspan`, by HTML's rules for the slots of a table.
//! - A `li` gets a marker child (`li-marker`), kept up to date after each
//!   update where the tree or a style changed.

use crate::{Diagnostic, Error, FrameStats, Kind, NodeId, PropDesc, TypeId, Ui, Value, atoms};
use rf_core::Atom;
use rf_markup::{AttrValue, Document, NodeKind};
use rf_util::FastSet;
use std::sync::Arc;

/// The name of the preset's stylesheet (the first sheet, so every other
/// sheet wins over it).
pub(crate) const SHEET: &str = "preset:html";

/// What browsers have built in, as far as it matters here: black text on
/// white at 16 px, blue links. In a layer, so any rule of the app wins,
/// whatever its selector (`:root { font-size: 13px }` brings back the
/// app's size).
const STYLES: &str = "
@layer preset-html {
  :root { font-size: 16px; color: black; background-color: white; user-select: text }
  head, title, meta { display: none }
  body { margin: 8px }
  p, ul, ol, dl, pre, figure, blockquote { margin: 1em 0 }
  blockquote, figure { margin-left: 40px; margin-right: 40px }
  h1, h2, h3, h4, h5, h6 { font-weight: bold }
  h1 { font-size: 2em; margin: 0.67em 0 }
  h2 { font-size: 1.5em; margin: 0.83em 0 }
  h3 { font-size: 1.17em; margin: 1em 0 }
  h4 { margin: 1.33em 0 }
  h5 { font-size: 0.83em; margin: 1.67em 0 }
  h6 { font-size: 0.67em; margin: 2.33em 0 }
  ul, ol { padding-left: 40px }
  li { position: relative }
  li-marker { position: absolute; top: 0; left: -40px; width: 34px; text-align: right; white-space: nowrap }
  dd { margin-left: 40px }
  hr { height: 1px; margin: 0.5em 0; background-color: currentColor; opacity: 0.4 }
  pre { font-family: mono; white-space: pre }
  a { color: #0000ee; text-decoration: underline; cursor: pointer }
  strong, th { font-weight: bold }
  em, cite, dfn, var { font-style: italic }
  u, ins { text-decoration: underline }
  s, del { text-decoration: line-through }
  kbd, samp { font-family: mono }
  small { font-size: 0.83em }
  sub { font-size: 0.83em; vertical-align: sub }
  sup { font-size: 0.83em; vertical-align: super }
  mark { color: black; background-color: yellow }
  button { padding: 1px 6px; border-width: 1px; border-color: #767676; border-radius: 3px; background-color: #efefef; color: black; text-align: center; cursor: default }
  table { display: grid; grid-auto-columns: minmax(0, 1fr) }
  thead, tbody, tfoot, tr { display: contents }
  td, th { padding: 1px }
  th, caption { text-align: center }
}
";

/// Boxes with `display: block` that hold blocks, text and inline elements.
const BLOCKS: &[&str] = &[
    "div", "section", "header", "footer", "nav", "main", "article", "aside", "form", "blockquote", "figure", "ul", "ol", "li", "dl", "dt", "dd", "body", "html", "head", "table", "thead", "tbody", "tfoot",
    "tr", "td", "th", "hr", "meta",
];
/// Text nodes: they hold text, spans and inline boxes.
const TEXTS: &[&str] = &["p", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "caption", "figcaption", "title", "a", "label", "button", "li-marker"];
/// The text nodes that sit in a line of text when they are inside text.
const INLINE_TEXTS: &[&str] = &["a", "label", "button"];
/// Rich text spans (`span`, `b`, `i` and `code` are built in).
const SPANS: &[&str] = &["strong", "em", "u", "s", "small", "mark", "sub", "sup", "br", "abbr", "cite", "dfn", "var", "kbd", "samp", "del", "ins", "q", "time"];

/// The look a span hands to the spans written inside it (they become
/// spans beside it): what its tag means in the preset's sheet.
fn implied_style(tag: &str) -> &'static str {
    match tag {
        "b" | "strong" => "font-weight: bold",
        "i" | "em" | "cite" | "dfn" | "var" => "font-style: italic",
        "u" | "ins" => "text-decoration: underline",
        "s" | "del" => "text-decoration: line-through",
        "code" | "kbd" | "samp" => "font-family: mono",
        "small" => "font-size: 0.83em",
        "mark" => "color: black; background-color: yellow",
        _ => "",
    }
}

/// The state of the preset in one `Ui`.
pub(crate) struct Html {
    blocks: FastSet<TypeId>,
    /// Types that sit in a line of text: the inline text nodes, images and fields.
    inline: FastSet<TypeId>,
    li: TypeId,
    marker: TypeId,
    list_style: Atom,
    /// `Context::structure_version` when `items` was made.
    structure: u64,
    /// Every `li` node.
    items: Vec<NodeId>,
    /// The table types: table, caption, thead, tbody, tfoot, tr, td, th.
    table: [TypeId; 8],
    /// `Context::structure_version` when the cells were last placed.
    placed: u64,
    colspan: Atom,
    rowspan: Atom,
}

/// Indexes into `Html::table`.
const TABLE: usize = 0;
const CAPTION: usize = 1;
const TR: usize = 5;

impl Ui {
    /// Turn the HTML preset on: the HTML element names (`div`, `p`, `h1`,
    /// `a`, `ul`, `table` ...) become node types and a stylesheet like a
    /// browser's built-in one becomes the lowest sheet. Markup loaded
    /// afterwards is read with HTML's rules for `<br>`, `<img>` and the
    /// like. A name that is already a type (a widget called `button`)
    /// keeps its type. Markup turns the preset on by itself with
    /// `<link rel="preset" href="html">`. See the guide page "Porting from
    /// the web".
    pub fn use_html_preset(&mut self) {
        if !cfg!(feature = "html-preset") {
            // the HTML element names then get an error that says why
            for tag in BLOCKS.iter().chain(TEXTS).chain(SPANS) {
                self.explain_missing_element(tag, "the HTML preset needs the renderfi feature 'html-preset', which this build leaves out");
            }
            return;
        }
        if self.html.is_some() {
            return;
        }
        let text = |name: &str| PropDesc::new(name, Kind::String, "");
        let block = [("display", Value::from("block"))];
        let add = |ui: &mut Ui, name: &str, base: &str, doc: &str, defaults: &[(&str, Value)], props: Vec<PropDesc>| {
            if ui.ctx.registry().find(ui.ctx.intern(name)).is_none() {
                // (the names and bases are fixed: this cannot fail)
                let _ = ui.ctx.add_type(name, base, doc, defaults, props);
            }
        };
        for &name in BLOCKS {
            let props = match name {
                "td" | "th" => vec![text("colspan").with_doc("How many columns the cell takes."), text("rowspan").with_doc("How many rows the cell takes (0: to the end of its row group)."), text("scope")],
                "ul" | "ol" | "li" => vec![text("list-style-type").with_doc("The marker of list items: disc, circle, square, decimal, none, or any text in quotes. Empty: from the list (ul: disc, ol: decimal).")],
                "meta" => vec![text("charset"), text("name"), text("content"), text("http-equiv")],
                "html" => vec![text("lang")],
                "form" => vec![text("action"), text("method")],
                _ => Vec::new(),
            };
            add(self, name, "box", "HTML preset: a block.", &block, props);
        }
        for &name in TEXTS {
            let (mut defaults, mut props) = (Vec::new(), Vec::new());
            match name {
                "a" => {
                    props = vec![text("href").with_doc("Where the link goes. The click sends the action 'link'; the app reads href from the target node."), text("target"), text("rel")];
                    defaults = vec![("on-click", Value::from("link")), ("role", Value::from("link"))];
                }
                "label" => props = vec![text("for").with_doc("id of the field the label names.")],
                "button" => {
                    props = vec![text("type"), text("name"), text("value")];
                    defaults = vec![("role", Value::from("button")), ("focusable", Value::Bool(true))];
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => defaults = vec![("role", Value::from("heading")), ("level", Value::Int(name[1..].parse().unwrap_or(1)))],
                _ => {}
            }
            add(self, name, "text", "HTML preset: text.", &defaults, props);
        }
        for &name in SPANS {
            add(self, name, "span", "HTML preset: rich text.", &[], Vec::new());
        }
        add(self, "img", "image", "HTML preset: an image.", &[], vec![text("alt").with_doc("Text for when the image cannot be seen.")]);

        let find = |ui: &Ui, name: &str| ui.ctx.registry().find(ui.ctx.intern(name));
        let set = |ui: &Ui, names: &[&str]| names.iter().filter_map(|n| find(ui, n)).collect::<FastSet<TypeId>>();
        let (Some(li), Some(marker)) = (find(self, "li"), find(self, "li-marker")) else { return };
        let Ok(table) = ["table", "caption", "thead", "tbody", "tfoot", "tr", "td", "th"].map(|n| find(self, n).ok_or(())).into_iter().collect::<Result<Vec<_>, ()>>() else { return };
        let mut inline = set(self, INLINE_TEXTS);
        inline.extend(set(self, &["img", "image", "svg", "input", "select"]));
        self.html = Some(Box::new(Html {
            blocks: set(self, BLOCKS),
            inline,
            li,
            marker,
            list_style: self.ctx.intern("list-style-type"),
            structure: u64::MAX,
            items: Vec::new(),
            table: [table[0], table[1], table[2], table[3], table[4], table[5], table[6], table[7]],
            placed: u64::MAX,
            colspan: self.ctx.intern("colspan"),
            rowspan: self.ctx.intern("rowspan"),
        }));
        let (sheet, _) = rf_markup::parse_stylesheet_partial(STYLES);
        self.sheets.insert(0, (SHEET.to_string(), sheet));
        self.rebuild_style_index();
    }

    /// True when [`Ui::use_html_preset`] was called (or markup asked for it).
    pub fn html_preset(&self) -> bool {
        cfg!(feature = "html-preset") && self.html.is_some()
    }

    fn type_of(&self, tag: &str) -> Option<TypeId> {
        self.ctx.lookup_atom(tag).and_then(|a| self.ctx.registry().find(a))
    }

    fn is_span_type(&self, ty: TypeId) -> bool {
        self.ctx.registry().find(atoms::SPAN).is_some_and(|s| self.ctx.registry().is_a(ty, s))
    }

    /// Is `node` a block container of the preset (see the module docs)?
    pub(crate) fn html_block(&self, node: NodeId) -> bool {
        if !self.html_preset() {
            return false;
        }
        match (&self.html, self.ctx.node(node)) {
            (Some(h), Some(n)) => h.blocks.contains(&n.ty),
            _ => false,
        }
    }

    /// The type an HTML element is made as, when it is not its tag: an
    /// `input` of type `checkbox`, `radio` or `range` is the widget of
    /// rf-widgets (`checkbox`, `radio`, `slider`). Without rf-widgets, these
    /// and `select` are errors that say so.
    pub(crate) fn html_type(&self, tag: &str, attrs: &[rf_markup::Attr]) -> Result<Option<&'static str>, String> {
        let widget = |what: &str, ty: &'static str| match self.ctx.registry().find(self.ctx.intern(ty)) {
            Some(_) => Ok(Some(ty)),
            None => Err(format!("{what} is the '{ty}' widget of rf-widgets: register the widgets before the markup is loaded (rf_widgets::register(&mut ui) in Rust)")),
        };
        match tag {
            "input" => match attrs.iter().find(|a| a.name == "type").map(|a| &a.value) {
                Some(AttrValue::String(t)) => match t.as_str() {
                    "checkbox" => widget("<input type=\"checkbox\">", "checkbox"),
                    "radio" => widget("<input type=\"radio\">", "radio"),
                    "range" => widget("<input type=\"range\">", "slider"),
                    _ => Ok(None),
                },
                _ => Ok(None),
            },
            "select" => widget("<select>", "select").map(|_| None),
            _ => Ok(None),
        }
    }

    /// An attribute HTML writes differently: `Some` when it was handled here.
    pub(crate) fn html_attr(&mut self, node: NodeId, tag: &str, name: &str, value: &AttrValue) -> Option<Result<(), String>> {
        if !self.html_preset() {
            return None;
        }
        // (the option's select takes it when its children are made: `html_select`)
        if (tag, name) == ("option", "selected") {
            return Some(Ok(()));
        }
        let AttrValue::String(v) = value else { return None };
        // an input that is a widget (see `html_type`), not a text field
        let field = tag != "input" || self.is_type(node, atoms::INPUT);
        match (tag, name) {
            ("input", "type") => Some(match v.as_str() {
                "text" | "email" | "search" | "tel" | "url" | "number" => Ok(()),
                "checkbox" | "radio" | "range" if !field => Ok(()),
                "password" => self.ctx.set(node, "password", true).map_err(|e| e.to_string()),
                other => Err(format!("<input type=\"{other}\"> is not in the HTML preset; use a widget of rf-widgets (checkbox, radio, slider) or a text field")),
            }),
            // a radio stores its value; a checkbox has none (forms do not submit)
            ("input", "value") if !field => Some(match self.ctx.type_info(node).is_some_and(|t| t.property(self.ctx.intern("value")).is_some()) {
                true => self.ctx.set(node, "value", v.as_str()).map_err(|e| e.to_string()),
                false => Ok(()),
            }),
            // radios with one name are one group
            ("input", "name") if !field && self.ctx.type_info(node).is_some_and(|t| t.property(self.ctx.intern("name")).is_some()) => Some(self.ctx.set(node, "name", v.as_str()).map_err(|e| e.to_string())),
            ("input" | "textarea", "value") => Some(self.ctx.set(node, atoms::TEXT, v.as_str()).map_err(|e| e.to_string())),
            // (forms do not submit: a field needs no name)
            ("input" | "textarea" | "select", "name" | "autocomplete") => Some(Ok(())),
            _ => None,
        }
    }

    /// After the options of a `select` were made: the select's value is
    /// that of its first option with `selected`.
    pub(crate) fn html_select(&mut self, doc: &Arc<Document>, i: usize, select: NodeId) {
        let attr = |c: usize, name: &str| match &doc.nodes[c].kind {
            NodeKind::Element { tag, attrs } if tag == "option" => attrs.iter().find(|a| a.name == name).map(|a| a.value.clone()),
            _ => None,
        };
        let Some(c) = doc.nodes[i].children.iter().copied().find(|&c| attr(c, "selected").is_some()) else { return };
        let value = match attr(c, "value") {
            Some(AttrValue::String(v)) => v,
            _ => doc.nodes[c].children.iter().filter_map(|&t| match &doc.nodes[t].kind {
                NodeKind::Text(t) => Some(t.trim()),
                _ => None,
            }).collect::<Vec<_>>().join(" "),
        };
        let _ = self.ctx.set(select, "value", value);
    }

    /// Build the children of block container `i` (an HTML block) into
    /// `node`. Blocks become children. A run of text and inline elements
    /// with text in it becomes one text node, so it flows in lines. In a
    /// run without text every element is a child of its own (a flex or
    /// grid item, or a block), a span in a text node of its own.
    pub(crate) fn html_children(&mut self, doc: &Arc<Document>, i: usize, node: NodeId, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) {
        let kids = &doc.nodes[i].children;
        let inline = |ui: &Ui, c: usize| match &doc.nodes[c].kind {
            NodeKind::Text(_) => true,
            NodeKind::Element { tag, .. } => ui.type_of(tag).is_some_and(|t| ui.is_span_type(t) || ui.html.as_ref().is_some_and(|h| h.inline.contains(&t))),
        };
        let blank = |c: usize| matches!(&doc.nodes[c].kind, NodeKind::Text(t) if t.trim().is_empty());
        let mut k = 0;
        while k < kids.len() {
            if !inline(self, kids[k]) {
                if let Some(child) = self.build_element(doc, kids[k], errors, created) {
                    let _ = self.ctx.append_child(node, child);
                }
                k += 1;
                continue;
            }
            let end = (k..kids.len()).find(|&e| !inline(self, kids[e])).unwrap_or(kids.len());
            let mut run = &kids[k..end];
            k = end;
            // space at the ends of a line of text shows nothing
            while run.first().is_some_and(|&c| blank(c)) {
                run = &run[1..];
            }
            while run.last().is_some_and(|&c| blank(c)) {
                run = &run[..run.len() - 1];
            }
            let has_text = run.iter().any(|&c| matches!(doc.nodes[c].kind, NodeKind::Text(_)) && !blank(c));
            if has_text {
                self.html_line(doc, run, node, errors, created);
            } else {
                for &c in run.iter().filter(|&&c| !blank(c)) {
                    let NodeKind::Element { tag, .. } = &doc.nodes[c].kind else { continue };
                    if self.type_of(tag).is_some_and(|t| self.is_span_type(t)) {
                        self.html_line(doc, &[c], node, errors, created);
                    } else if let Some(child) = self.build_element(doc, c, errors, created) {
                        let _ = self.ctx.append_child(node, child);
                    }
                }
            }
        }
    }

    /// One text node under `node` for the markup nodes `run` (text and
    /// inline elements).
    fn html_line(&mut self, doc: &Arc<Document>, run: &[usize], node: NodeId, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) {
        // only text: a plain text node, as without the preset
        if let [c] = run
            && let NodeKind::Text(t) = &doc.nodes[*c].kind
        {
            if let Some(child) = self.html_text(atoms::TEXT, t, doc, *c, errors, created) {
                let _ = self.ctx.append_child(node, child);
            }
            return;
        }
        let Some(line) = self.html_text(atoms::TEXT, "", doc, run[0], errors, created) else { return };
        let _ = self.ctx.append_child(node, line);
        let last = run.len() - 1;
        for (n, &c) in run.iter().enumerate() {
            let mut pieces = Vec::new();
            match &doc.nodes[c].kind {
                NodeKind::Text(t) => {
                    let t = if n == 0 { t.trim_start() } else { t };
                    let t = if n == last { t.trim_end() } else { t };
                    pieces.extend(self.html_text(atoms::SPAN, t, doc, c, errors, created));
                }
                NodeKind::Element { .. } => self.html_inline(doc, c, "", errors, created, &mut pieces),
            }
            for p in pieces {
                let _ = self.ctx.append_child(line, p);
            }
        }
    }

    fn html_text(&mut self, ty: Atom, text: &str, doc: &Arc<Document>, i: usize, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) -> Option<NodeId> {
        self.text_child(ty, text, doc, i, errors, created)
    }

    /// Build inline element `c` for a line of text. A span with elements
    /// inside does not nest: its own text becomes spans of its type, and
    /// the spans inside it come beside them with `carried` (the look of
    /// the spans around) plus this span's look as their style.
    pub(crate) fn html_inline(&mut self, doc: &Arc<Document>, c: usize, carried: &str, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>, out: &mut Vec<NodeId>) {
        let NodeKind::Element { tag, attrs } = &doc.nodes[c].kind else { return };
        let is_span = self.type_of(tag).is_some_and(|t| self.is_span_type(t));
        let nested = doc.nodes[c].children.iter().any(|&k| matches!(doc.nodes[k].kind, NodeKind::Element { .. }));
        // (documents that are not trusted go the checked way, element by element)
        if !is_span || (!nested && carried.is_empty()) || self.sandbox.building.is_some() {
            out.extend(self.build_element(doc, c, errors, created));
            return;
        }
        let own = attrs.iter().find(|a| a.name == "style").and_then(|a| match &a.value {
            AttrValue::String(s) => Some(s.as_str()),
            _ => None,
        });
        let inner = format!("{carried};{};{}", implied_style(tag), own.unwrap_or(""));
        let mut first = true;
        for &k in &doc.nodes[c].children {
            match &doc.nodes[k].kind {
                NodeKind::Text(t) => {
                    let Ok(n) = self.ctx.create(tag.as_str()) else { continue };
                    created.push(n);
                    self.note_source(n, doc, c);
                    let _ = self.set_style(n, carried);
                    for a in attrs.iter().filter(|a| first || a.name != "id") {
                        if let Err(e) = self.apply_attr(n, a) {
                            errors.push(Diagnostic { pos: a.pos, message: self.explain_attr_error(n, &a.name, &e) });
                        }
                    }
                    let _ = self.ctx.set(n, atoms::TEXT, t.as_str());
                    first = false;
                    out.push(n);
                }
                NodeKind::Element { .. } => self.html_inline(doc, k, &inner, errors, created, out),
            }
        }
    }

    /// The marker of list item `li`: its `list-style-type` (set on the
    /// item, from the sheets, or the list's) as the text to show.
    fn marker_text(&self, h: &Html, li: NodeId) -> Option<String> {
        let node = self.ctx.node(li)?;
        let declared = |n: NodeId| {
            let own = self.ctx.get_set(n, h.list_style).or_else(|| self.frame.sheet_value(n, h.list_style));
            own.and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
        };
        let parent = node.parent?;
        let ordered = self.type_of("ol").is_some_and(|ol| self.ctx.node(parent).is_some_and(|p| p.ty == ol));
        let kind = declared(li).or_else(|| declared(parent)).unwrap_or_else(|| if ordered { "decimal" } else { "disc" }.to_string());
        Some(match kind.as_str() {
            "none" => return None,
            "disc" => "\u{2022}".to_string(),
            "circle" => "\u{25E6}".to_string(),
            "square" => "\u{25AA}".to_string(),
            "decimal" => {
                let before = self.ctx.node(parent)?.children.iter().take_while(|&&c| c != li).filter(|&&c| self.ctx.node(c).is_some_and(|n| n.ty == h.li)).count();
                format!("{}.", before + 1)
            }
            // any other text is the marker itself
            other => other.trim_matches(['"', '\'']).to_string(),
        })
    }

    /// Keep the markers of the list items right. Called after an update;
    /// true when a marker was made, changed or removed (the caller updates
    /// again). The list of items is found again only when the tree's
    /// structure changed; the markers are checked only when a node was
    /// styled.
    pub(crate) fn html_sync(&mut self, stats: &FrameStats) -> bool {
        let Some(mut h) = self.html.take() else { return false };
        let version = self.ctx.structure_version();
        let scanned = version != h.structure;
        if scanned {
            h.items = self.ctx.tree().iter().filter(|n| n.ty == h.li).map(|n| n.id).collect();
            h.structure = version;
        }
        let mut changed = false;
        if scanned || stats.styled > 0 {
            for k in 0..h.items.len() {
                let li = h.items[k];
                let Some(node) = self.ctx.node(li) else { continue };
                let marker = node.children.first().copied().filter(|&c| self.ctx.node(c).is_some_and(|n| n.ty == h.marker));
                let want = if node.parent.is_some() { self.marker_text(&h, li) } else { None };
                changed |= matches!(self.set_marker(li, marker, want), Ok(true));
            }
        }
        if changed {
            // (the markers are no list items: the list is still right)
            h.structure = self.ctx.structure_version();
        }
        self.html = Some(h);
        changed
    }

    /// Before an update: give the cells of the tables their places. All
    /// tables after a change of the tree's structure; else only the tables
    /// of cells that changed (a new `colspan`, say). Most updates look at
    /// the list of changed nodes only.
    pub(crate) fn html_tables(&mut self) {
        let Some(mut h) = self.html.take() else { return };
        let version = self.ctx.structure_version();
        let is = |ui: &Ui, n: NodeId, k: std::ops::Range<usize>| ui.ctx.node(n).is_some_and(|n| h.table[k].contains(&n.ty));
        let tables: Vec<NodeId> = if version != h.placed {
            self.ctx.tree().iter().filter(|n| n.ty == h.table[TABLE]).map(|n| n.id).collect()
        } else {
            let mut t: Vec<NodeId> = Vec::new();
            for &n in self.ctx.tree().changed() {
                if is(self, n, 6..8)
                    && let Some(table) = std::iter::successors(Some(n), |&a| self.ctx.node(a).and_then(|x| x.parent)).find(|&a| is(self, a, TABLE..TABLE + 1))
                    && !t.contains(&table)
                {
                    t.push(table);
                }
            }
            t
        };
        for table in tables {
            self.place_cells(&h, table);
        }
        h.placed = version;
        self.html = Some(h);
    }

    /// The slots of a table (HTML's table model, without its layout): row
    /// by row, each cell takes the first column that no cell above spans
    /// into, `colspan` columns wide and `rowspan` rows tall. A caption
    /// takes the first row, all columns wide.
    fn place_cells(&mut self, h: &Html, table: NodeId) {
        let kids = |ui: &Ui, n: NodeId| ui.ctx.node(n).map_or(Vec::new(), |n| n.children.clone());
        let ty = |ui: &Ui, n: NodeId| ui.ctx.node(n).map(|n| n.ty);
        let (mut caption, mut rows) = (None, Vec::new());
        for c in kids(self, table) {
            match ty(self, c) {
                Some(t) if t == h.table[CAPTION] => caption = caption.or(Some(c)),
                Some(t) if t == h.table[TR] => rows.push((c, usize::MAX)),
                // a row group: a rowspan of 0 reaches its end
                Some(t) if h.table[2..5].contains(&t) => {
                    let group: Vec<NodeId> = kids(self, c).into_iter().filter(|&r| ty(self, r) == Some(h.table[TR])).collect();
                    let end = rows.len() + group.len();
                    rows.extend(group.into_iter().map(|r| (r, end)));
                }
                _ => {}
            }
        }
        let span = |ui: &Ui, cell: NodeId, name: Atom| ui.ctx.get_set(cell, name).and_then(Value::as_str).and_then(|v| v.trim().parse::<u32>().ok());
        let first = caption.is_some() as usize;
        // for each column: the first row that no cell spans into yet
        let mut free: Vec<usize> = Vec::new();
        let mut places = Vec::new();
        let n = rows.len();
        for (r, &(tr, group_end)) in rows.iter().enumerate() {
            let end = group_end.min(n);
            let mut c = 0;
            for cell in kids(self, tr).into_iter().filter(|&x| ty(self, x).is_some_and(|t| h.table[6..8].contains(&t))) {
                while free.get(c).is_some_and(|&f| f > r) {
                    c += 1;
                }
                let cols = span(self, cell, h.colspan).unwrap_or(1).clamp(1, 1000) as usize;
                let tall = match span(self, cell, h.rowspan) {
                    Some(0) => end - r,
                    v => (v.unwrap_or(1) as usize).clamp(1, (end - r).max(1)),
                };
                if free.len() < c + cols {
                    free.resize(c + cols, 0);
                }
                free[c..c + cols].iter_mut().for_each(|f| *f = r + tall);
                places.push((cell, format!("{} / span {tall}", first + r + 1), format!("{} / span {cols}", c + 1)));
                c += cols;
            }
        }
        if let Some(cap) = caption {
            places.push((cap, "1".to_string(), format!("1 / span {}", free.len().max(1))));
        }
        for (cell, row, col) in places {
            for (name, v) in [("grid-row", row), ("grid-column", col)] {
                if self.ctx.get_set(cell, self.ctx.intern(name)).and_then(Value::as_str) != Some(v.as_str()) {
                    let _ = self.ctx.set(cell, name, v);
                }
            }
        }
    }

    fn set_marker(&mut self, li: NodeId, marker: Option<NodeId>, want: Option<String>) -> Result<bool, Error> {
        match (marker, want) {
            (None, None) => Ok(false),
            (Some(m), None) => self.ctx.destroy(m).map(|_| true),
            (Some(m), Some(text)) => {
                if self.ctx.get_set(m, atoms::TEXT).and_then(Value::as_str) == Some(text.as_str()) {
                    return Ok(false);
                }
                self.ctx.set(m, atoms::TEXT, text).map(|_| true)
            }
            (None, Some(text)) => {
                let m = self.ctx.create("li-marker")?;
                self.ctx.set(m, atoms::TEXT, text)?;
                self.ctx.insert_child(li, 0, m).map(|_| true)
            }
        }
    }
}
