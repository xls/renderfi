//! The HTML preset: the element names of HTML as node types, with a
//! stylesheet like the one browsers have built in. Opt-in
//! ([`Ui::use_html_preset`], or `<link rel="preset" href="html">` in
//! markup); without it none of this runs.
//!
//! How HTML maps onto the engine:
//! - Block containers (`div`, `section`, `li`, `td` ...) are boxes with
//!   `display: block`. Text and inline elements written straight inside
//!   one become a text node (as browsers make anonymous boxes).
//! - `p`, `h1` to `h6`, `pre` and `caption` are text nodes; `strong`,
//!   `em`, `u` ... are rich text spans, and spans nest like the elements.
//!   `a` and `label` are text nodes with `display: inline`: inside text
//!   they flow in it like a span (a link breaks across lines and stays one
//!   link); alone, or with another `display`, they are boxes.
//! - A `button` is a box (a flex row that centers its content), so it can
//!   hold an icon and text like on the web; its content is built like a
//!   block's. With rf-widgets it is the `button` widget, built the same way.
//! - Tables are grids: a `table` is one grid; its row groups and rows
//!   have `display: contents`, so the cells are the grid's items. The
//!   preset gives every cell its place (`grid-row`, `grid-column`) from
//!   `colspan` and `rowspan`, by HTML's rules for the slots of a table.
//! - A `li` gets a marker child (`li-marker`), kept up to date after each
//!   update where the tree or a style changed. Its number is the
//!   `list-item` counter (counters.rs): `ol` and `ul` start it (`start`,
//!   `reversed`), each `li` adds one to it (`value` sets it).

use crate::{Diagnostic, Error, FrameStats, Kind, NodeId, PropDesc, TypeId, Ui, Value, atoms};
use rf_core::Atom;
use rf_markup::{Document, NodeKind};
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
  :root { font-size: 16px; color: black; user-select: text }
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
  a, label { display: inline }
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
  button { display: inline-flex; align-items: center; justify-content: center; padding: 1px 6px; border-width: 1px; border-color: #767676; border-radius: 3px; background-color: #efefef; color: black; text-align: center; cursor: default; user-select: none }
  table { display: grid; grid-auto-columns: minmax(0, 1fr) }
  thead, tbody, tfoot, tr { display: contents }
  td, th { padding: 1px }
  th, caption { text-align: center }
  [hidden] { display: none }
  form { display: block }
  fieldset { margin: 0 2px; padding: 0.35em 0.75em 0.625em; border-width: 2px; border-color: #c0c0c0 }
  legend { padding: 0 2px }
  details:not([open]) > :not(summary) { display: none }
  summary { cursor: pointer }
  summary::before { content: '\\25B8  ' }
  details[open] > summary::before { content: '\\25BE  ' }
  video { width: 300px; height: 150px; background-color: black }
  audio { width: 300px; height: 54px; background-color: #f1f3f4 }
  file-input { padding: 1px 6px; border-width: 1px; border-color: #767676; border-radius: 3px; background-color: #efefef; color: black; white-space: nowrap }
  progress, meter { width: 10em; height: 1em }
}
";

/// The look of the preset's own `dialog` (rf-widgets' dialog has its own):
/// in the middle of the window, over a dimmed page when it is modal.
const DIALOG_STYLES: &str = "
@layer preset-html {
  dialog { position: fixed; left: 50%; top: 50%; transform: translate(-50%, -50%); padding: 1em; border-width: 1px; border-color: black; background-color: white; color: black }
  dialog:not([open]) { display: none }
  dialog[modal] { box-shadow: 0 0 0 100vmax rgba(0, 0, 0, 0.1) }
}
";

/// Boxes with `display: block` that hold blocks, text and inline elements.
const BLOCKS: &[&str] = &[
    "div", "section", "header", "footer", "nav", "main", "article", "aside", "form", "blockquote", "figure", "ul", "ol", "li", "dl", "dt", "dd", "body", "html", "head", "table", "thead", "tbody", "tfoot",
    "tr", "td", "th", "hr", "meta",
];
/// Text nodes: they hold text, spans and inline boxes.
const TEXTS: &[&str] = &["p", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "caption", "figcaption", "title", "a", "label", "li-marker"];
/// The nodes that sit in a line of text when they are inside text.
const INLINE_TEXTS: &[&str] = &["a", "label", "button"];
/// Rich text spans (`span`, `b`, `i` and `code` are built in).
const SPANS: &[&str] = &["strong", "em", "u", "s", "small", "mark", "sub", "sup", "br", "abbr", "cite", "dfn", "var", "kbd", "samp", "del", "ins", "q", "time", "wbr"];

/// The state of the preset in one `Ui`.
pub(crate) struct Html {
    /// The types whose content is built like a block's (`html_children`):
    /// the blocks and `button`.
    blocks: FastSet<TypeId>,
    /// The type of `button` (the preset's or the widget of rf-widgets).
    pub(crate) button: Option<TypeId>,
    /// Types that sit in a line of text: the inline text nodes, images and fields.
    inline: FastSet<TypeId>,
    li: TypeId,
    /// The types of `ol` and `ul`: they start the `list-item` counter.
    lists_types: [TypeId; 2],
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
    /// The type of `label`.
    pub(crate) label: Option<TypeId>,
    /// (label, the control it names), found again when the tree's
    /// structure changed (html_forms.rs).
    pub(crate) labels: Vec<(NodeId, NodeId)>,
    /// The `form` type, when the preset made it (with rf-app-kit's forms,
    /// `form` is theirs and they submit it: html_forms.rs).
    pub(crate) own_form: Option<TypeId>,
    /// The type of `form`, whoever made it.
    pub(crate) form: Option<TypeId>,
    /// Combo-boxes of `<input list>` and the id of their datalist, until
    /// the page is built (html_elements.rs).
    pub(crate) lists: Vec<(NodeId, String)>,
    /// The `min` of meters, until they are built.
    pub(crate) meter_min: Vec<(NodeId, f64)>,
    /// The node with `autofocus`: it gets the focus after the next update.
    pub(crate) autofocus: Option<NodeId>,
    /// The first value of each field of the preset's forms, for a reset:
    /// (field, (its property, the value)).
    pub(crate) first: Vec<(NodeId, (Atom, Value))>,
    /// The root that was given a color scheme (`light_page`).
    scheme_root: NodeId,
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
            for tag in BLOCKS.iter().chain(TEXTS).chain(SPANS).chain(&["button", "img"]) {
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
        // (rf-app-kit's forms have their own `form`)
        let had_form = self.ctx.registry().find(self.ctx.intern("form")).is_some();
        for &name in BLOCKS {
            let props = match name {
                "td" | "th" => vec![text("colspan").with_doc("How many columns the cell takes."), text("rowspan").with_doc("How many rows the cell takes (0: to the end of its row group)."), text("scope")],
                "ul" | "ol" | "li" => {
                    let paint = rf_core::flags::PAINT;
                    let mut props = vec![text("list-style-type").with_doc("The marker of list items: disc, circle, square, decimal, decimal-leading-zero, lower-alpha, upper-alpha, lower-roman, upper-roman, lower-greek, none, or any text in quotes. Empty: from the list (ul: disc, ol: decimal).")];
                    match name {
                        "ol" => props.extend([text("start").with_flags(paint).with_doc("The number of the first item."), PropDesc::new("reversed", Kind::Bool, false).with_flags(paint).with_doc("True: the items count down.")]),
                        "li" => props.push(text("value").with_flags(paint).with_doc("The number of this item; the items after it go on from it.")),
                        _ => {}
                    }
                    props
                }
                "meta" => vec![text("charset"), text("name"), text("content"), text("http-equiv")],
                "form" => vec![
                    text("action"),
                    text("method"),
                    text("on-submit").with_doc("Action name sent (event 'submit', payload: the form's data) when the form is submitted: Enter in a field, a submit button. Default: the action 'submit'."),
                    text("on-reset").with_doc("Action name sent (event 'reset') after a reset button put the fields back. Default: the action 'reset'."),
                ],
                _ => Vec::new(),
            };
            add(self, name, "box", "HTML preset: a block.", &block, props);
        }
        // (with rf-widgets, `button` is its widget: a box too)
        let button = [("role", Value::from("button")), ("focusable", Value::Bool(true))];
        add(self, "button", "box", "HTML preset: a button. A box that holds text, icons and other elements.", &button, vec![text("type"), text("name"), text("value")]);
        for &name in TEXTS {
            let (mut defaults, mut props) = (Vec::new(), Vec::new());
            match name {
                "a" => {
                    props = vec![text("href").with_doc("Where the link goes. The click sends the action 'link' with the href as its payload; the action's node has target and rel."), text("target"), text("rel")];
                    defaults = vec![("on-click", Value::from("link")), ("role", Value::from("link"))];
                }
                "label" => props = vec![text("for").with_doc("id of the field the label names.")],
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => defaults = vec![("role", Value::from("heading")), ("level", Value::Int(name[1..].parse().unwrap_or(1)))],
                _ => {}
            }
            add(self, name, "text", "HTML preset: text.", &defaults, props);
        }
        for &name in SPANS {
            add(self, name, "span", "HTML preset: rich text.", &[], Vec::new());
        }
        // (as on the web: `object-fit: fill` is the initial value)
        add(self, "img", "image", "HTML preset: an image. Its picture fills the box (object-fit: fill), as on the web.", &[("fit", Value::from("fill"))], vec![text("alt").with_doc("Text for when the image cannot be seen.")]);
        // forms, media, details, dialog (html_elements.rs)
        let had_dialog = self.ctx.registry().find(self.ctx.intern("dialog")).is_some();
        self.html_more_types();

        let find = |ui: &Ui, name: &str| ui.ctx.registry().find(ui.ctx.intern(name));
        let set = |ui: &Ui, names: &[&str]| names.iter().filter_map(|n| find(ui, n)).collect::<FastSet<TypeId>>();
        let (Some(li), Some(marker), Some(ol), Some(ul)) = (find(self, "li"), find(self, "li-marker"), find(self, "ol"), find(self, "ul")) else { return };
        let Ok(table) = ["table", "caption", "thead", "tbody", "tfoot", "tr", "td", "th"].map(|n| find(self, n).ok_or(())).into_iter().collect::<Result<Vec<_>, ()>>() else { return };
        let mut inline = set(self, INLINE_TEXTS);
        inline.extend(set(self, &["img", "image", "svg", "input", "select", "output", "file-input", "progress", "meter"]));
        let mut blocks = set(self, BLOCKS);
        // (the preset's own; a widget of the name builds its content itself)
        blocks.extend(set(self, &["fieldset", "details", "video", "audio"]));
        if !had_dialog {
            blocks.extend(find(self, "dialog"));
        }
        let button = find(self, "button");
        blocks.extend(button);
        let own_form = if had_form { None } else { find(self, "form") };
        self.html = Some(Box::new(Html {
            blocks,
            button,
            inline,
            li,
            lists_types: [ol, ul],
            marker,
            list_style: self.ctx.intern("list-style-type"),
            structure: u64::MAX,
            items: Vec::new(),
            table: [table[0], table[1], table[2], table[3], table[4], table[5], table[6], table[7]],
            placed: u64::MAX,
            colspan: self.ctx.intern("colspan"),
            rowspan: self.ctx.intern("rowspan"),
            label: find(self, "label"),
            labels: Vec::new(),
            own_form,
            form: find(self, "form"),
            lists: Vec::new(),
            meter_min: Vec::new(),
            autofocus: None,
            first: Vec::new(),
            scheme_root: NodeId::NULL,
        }));
        let styles = if had_dialog { STYLES.to_string() } else { format!("{STYLES}{DIALOG_STYLES}") };
        let (sheet, _) = rf_markup::parse_stylesheet_partial(&styles);
        self.sheets.insert(0, (SHEET.to_string(), Arc::new(sheet)));
        self.rebuild_style_index();
        // (the page is white, or the color of body: frame.rs, `Canvas`)
        let body = self.type_of("body");
        self.frame.set_canvas_body(body);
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

    /// Build the children of block container `i` (an HTML block) into
    /// `node`. Blocks become children. A run of text and inline elements
    /// with text in it becomes one text node, so it flows in lines. In a
    /// run without text every element is a child of its own (a flex or
    /// grid item, or a block), a span in a text node of its own.
    pub(crate) fn html_children(&mut self, doc: &Arc<Document>, i: usize, node: NodeId, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) {
        let kids = &doc.nodes[i].children;
        // a button is a flex row: each box in it (an icon, say) is an item
        // of its own, and only text and spans flow together
        let flex = self.html.as_ref().is_some_and(|h| h.button.is_some() && self.ctx.node(node).map(|n| n.ty) == h.button);
        let inline = |ui: &Ui, c: usize| match &doc.nodes[c].kind {
            NodeKind::Text(_) => true,
            NodeKind::Element { tag, .. } => ui.type_of(tag).is_some_and(|t| ui.is_span_type(t) || (!flex && ui.html.as_ref().is_some_and(|h| h.inline.contains(&t)))),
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
                NodeKind::Element { .. } => pieces.extend(self.build_element(doc, c, errors, created)),
            }
            for p in pieces {
                let _ = self.ctx.append_child(line, p);
            }
        }
    }

    fn html_text(&mut self, ty: Atom, text: &str, doc: &Arc<Document>, i: usize, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) -> Option<NodeId> {
        self.text_child(ty, text, doc, i, errors, created)
    }

    /// The marker of list item `li`: its `list-style-type` (set on the
    /// item, from the sheets, or the list's) as the text to show, with the
    /// value of the `list-item` counter at the item (counters.rs).
    fn marker_text(&self, h: &Html, li: NodeId) -> Option<String> {
        let node = self.ctx.node(li)?;
        let declared = |n: NodeId| {
            let own = self.frame.declared(&self.ctx, n, h.list_style);
            own.as_ref().and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
        };
        let parent = node.parent?;
        let ordered = self.ctx.node(parent).is_some_and(|p| p.ty == h.lists_types[0]);
        let kind = declared(li).or_else(|| declared(parent)).unwrap_or_else(|| if ordered { "decimal" } else { "disc" }.to_string());
        let n = self.counters.at(li).and_then(|s| s.iter().find(|(name, _)| &**name == "list-item")).and_then(|(_, v)| v.last().copied()).unwrap_or(1);
        rf_markup::marker_text(n, &kind)
    }

    /// What the HTML preset does to counters at `node`: `ol` and `ul`
    /// start the `list-item` counter (from `start`, counting down with
    /// `reversed`) unless their `counter-reset` names it; a `li` adds one
    /// to it, and its `value` sets it.
    pub(crate) fn html_counter_ops(&self, node: NodeId, ops: &mut crate::counters::Ops) {
        let Some(h) = self.html.as_deref() else { return };
        let Some(ty) = self.ctx.node(node).map(|n| n.ty) else { return };
        let attr = |name: &str| match self.ctx.lookup_atom(name).and_then(|a| self.ctx.get_set(node, a)) {
            Some(Value::String(s)) => Some(s.trim().to_string()),
            Some(Value::Bool(b)) => b.then(String::new),
            Some(Value::Int(i)) => Some(i.to_string()),
            _ => None,
        };
        let number = |name: &str| attr(name).and_then(|v| v.parse::<i64>().ok());
        if h.lists_types.contains(&ty) {
            if ops.reset.iter().any(|o| o.name == "list-item") {
                return;
            }
            let reversed = ty == h.lists_types[0] && attr("reversed").is_some_and(|v| !v.eq_ignore_ascii_case("false"));
            let start = if ty == h.lists_types[0] { number("start") } else { None };
            let value = match (start, reversed) {
                (Some(s), false) => Some(s.saturating_sub(1)),
                (Some(s), true) => Some(s.saturating_add(1)),
                (None, _) => None,
            };
            ops.reset.push(rf_markup::CounterOp { name: "list-item".into(), value, reversed });
        } else if ty == h.li {
            ops.list_item = true;
            if let Some(v) = number("value")
                && !ops.set.iter().any(|o| o.name == "list-item")
            {
                ops.set.push(rf_markup::CounterOp { name: "list-item".into(), value: Some(v), reversed: false });
            }
        }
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
            h.labels = self.html_labels(h.label);
            h.structure = version;
        }
        let mut changed = false;
        changed |= self.light_page(&mut h);
        if scanned {
            // the lists and items take part in the counters (counters.rs)
            for &li in &h.items {
                self.counters.set_user(li, crate::counters::user::LIST_ITEM, true);
            }
        }
        if scanned || stats.styled > 0 || !self.counters.changed.is_empty() {
            for k in 0..h.items.len() {
                let li = h.items[k];
                let Some(node) = self.ctx.node(li) else { continue };
                // (the first child, or the second after a ::before node, which stays first)
                let marker = node.children.iter().take(2).copied().find(|&c| self.ctx.node(c).is_some_and(|n| n.ty == h.marker));
                let want = if node.parent.is_some() { self.marker_text(&h, li) } else { None };
                changed |= matches!(self.set_marker(li, marker, want), Ok(true));
            }
        }
        if changed {
            // (the markers are no list items: the list is still right)
            h.structure = self.ctx.structure_version();
        }
        let focus = h.autofocus.take();
        self.html = Some(h);
        if scanned {
            // the fields and buttons of forms send their actions (html_forms.rs)
            changed |= self.html_wire_forms();
        }
        if let Some(f) = focus {
            self.focus(Some(f));
        }
        changed
    }

    /// A page of the preset is light, like a browser's page: its root gets
    /// the class `light` (the widgets' light colors) unless the page chose
    /// a side with the class `dark` or `light` (`skin::set_scheme` does).
    /// Done once for each root.
    fn light_page(&mut self, h: &mut Html) -> bool {
        let Some(root) = self.ctx.root().filter(|&r| r != h.scheme_root) else { return false };
        h.scheme_root = root;
        let chosen = self.has_class(root, "dark") || self.has_class(root, "light");
        !chosen && self.add_class(root, "light").is_ok()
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
