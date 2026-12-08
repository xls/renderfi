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
//! - A `button` is a box (a flex row that centers its content while its
//!   display is its own, as in browsers: `display: flex` or `grid` from
//!   the app makes it a plain container), so it can
//!   hold an icon and text like on the web; its content is built like a
//!   block's. With rf-widgets it is the `button` widget, built the same way.
//!   Its border is Chromium's `2px outset`: 2 px in the layout, drawn as
//!   a thin gray line at the edge (the theme) until the page sets a
//!   border or a background of its own. Its colors follow
//!   `color-scheme`: Chromium's dark ones in the dark scheme.
//! - Tables are grids: a `table` is one grid; its row groups and rows
//!   have `display: contents`, so the cells are the grid's items. The
//!   preset gives every cell its place (`grid-row`, `grid-column`) from
//!   `colspan` and `rowspan`, by HTML's rules for the slots of a table.
//! - A `li` has `display: list-item`, so it gets a marker (markers.rs).
//!   Its number is the `list-item` counter (counters.rs): `ol` and `ul`
//!   start it (`start`, `reversed`), each list item adds one to it (the
//!   `value` of a `li` sets it).

use crate::{Diagnostic, Kind, NodeId, PropDesc, TypeId, Ui, Value, atoms};
use rf_core::Atom;
use rf_markup::{Document, NodeKind};
use rf_util::{FastMap, FastSet};
use std::sync::Arc;

/// The name of the preset's stylesheet (the first sheet, so every other
/// sheet wins over it).
pub(crate) const SHEET: &str = "preset:html";

/// What browsers have built in, as far as it matters here: black text on
/// white at 16 px, `line-height: normal` (the height from the font), blue
/// links. In a layer, so any rule of the app wins (but for the content
/// of a closed `details`: `!important` in the layer keeps it hidden, as
/// the hidden slot of a browser does),
/// whatever its selector (`:root { font-size: 13px }` brings back the
/// app's size). `--rf-select-height: auto`: the select widget of rf-widgets
/// is its line, padding and border high, as in a browser (the skins give
/// it a fixed height in an app). `--rf-field-height: auto` does the same
/// for the date, time and number fields and the combo-box, and the text
/// of their inner field starts where the page's padding ends, as in a
/// text input (`--rf-date-input-padding: 1px 0`: Chromium's date field
/// has 1 px above and below its text). `--rf-check-height: auto`: a
/// checkbox and a radio are as tall as their 13 px box.
/// `--rf-button-overflow-y: visible`: a button of the page does not cut
/// what stands out of it (rf-widgets' button does in an app).
const STYLES: &str = "
@layer preset-html {
  :root { font-size: 16px; line-height: normal; color-scheme: light; color: light-dark(black, white); background-color: light-dark(transparent, #121212); user-select: text; --rf-select-height: auto;
    --rf-field-height: auto; --rf-combo-input-padding: 0; --rf-date-input-padding: 1px 0; --rf-check-height: auto; --rf-button-overflow-y: visible }
  head, title, meta, base, template, noscript, area, track, colgroup, col, optgroup { display: none }
  html, body, div, section, header, footer, nav, main, article, aside, address, hgroup, search, blockquote, figure, figcaption, ul, ol, menu, dl, dt, dd, p, h1, h2, h3, h4, h5, h6, pre, hr, fieldset, details, summary { display: block }
  body { margin: 8px }
  p, ul, ol, menu, dl, pre, figure, blockquote { margin: 1em 0 }
  :is(ul, ol, menu, dl) :is(ul, ol, menu, dl) { margin-top: 0; margin-bottom: 0 }
  blockquote, figure { margin-left: 40px; margin-right: 40px }
  h1, h2, h3, h4, h5, h6 { font-weight: bold }
  h1 { font-size: 2em; margin: 0.67em 0 }
  h2 { font-size: 1.5em; margin: 0.83em 0 }
  h3 { font-size: 1.17em; margin: 1em 0 }
  h4 { margin: 1.33em 0 }
  h5 { font-size: 0.83em; margin: 1.67em 0 }
  h6 { font-size: 0.67em; margin: 2.33em 0 }
  ul, ol, menu { padding-left: 40px }
  ol { list-style-type: decimal }
  ul, menu { list-style-type: disc }
  :is(ul, ol, menu) :is(ul, menu) { list-style-type: circle }
  :is(ul, ol, menu) :is(ul, ol, menu) :is(ul, menu) { list-style-type: square }
  li { display: list-item }
  dd { margin-left: 40px }
  hr { height: 0; margin: 0.5em auto; border-width: 1px; border-style: inset; border-color: gray; color: gray; overflow: hidden }
  pre { font-family: mono; white-space: pre }
  a, label, text { display: inline }
  br { white-space: pre-line }
  a { color: #0000ee; text-decoration: underline; cursor: pointer }
  strong, th { font-weight: bold }
  em, i, cite, dfn, var, address { font-style: italic }
  abbr[title] { text-decoration: underline dotted }
  q::before { content: open-quote }
  q::after { content: close-quote }
  bdi, output { unicode-bidi: isolate }
  bdo { unicode-bidi: bidi-override }
  slot { display: contents }
  u, ins { text-decoration: underline }
  s, del { text-decoration: line-through }
  code, kbd, samp { font-family: mono }
  small { font-size: 0.83em }
  sub { font-size: 0.83em; vertical-align: sub; line-height: normal }
  sup { font-size: 0.83em; vertical-align: super; line-height: normal }
  mark { color: black; background-color: yellow }
  button { display: inline-block; padding: 1px 6px; border-width: 2px; border-style: outset; border-color: light-dark(#767676, #6b6b6b); border-radius: 3px; background-color: light-dark(#efefef, #6b6b6b); color: light-dark(black, white); text-align: center; cursor: default; user-select: none }
  input, textarea, select { text-align: start }
  button, input, select, textarea, option, optgroup, number-field[type=number], combo-box, date-picker, time-picker, file-input { font-family: initial; font-size: 13.3333px; font-weight: normal; font-style: normal; line-height: normal; letter-spacing: normal; word-spacing: normal; text-transform: none; text-indent: 0 }
  textarea { font-family: mono }
  table { display: grid; grid-auto-columns: minmax(0, 1fr) }
  thead, tbody, tfoot, tr { display: contents-box }
  td, th { padding: 1px }
  th, caption { text-align: center }
  [hidden] { display: none }
  form { display: block }
  fieldset { margin: 0 2px; padding: 0.35em 0.75em 0.625em; border-width: 2px; border-color: #c0c0c0 }
  legend { padding: 0 2px }
  details:not([open]) > :not(summary) { display: none !important }
  summary { cursor: pointer }
  summary::before { content: '\\25B8  ' }
  details[open] > summary::before { content: '\\25BE  ' }
  video { object-fit: contain }
  video:not([width-hint]) { width: 300px }
  video:not([height-hint]) { height: 150px }
  audio { width: 300px; height: 54px; background-color: #f1f3f4 }
  iframe { border-width: 2px; border-style: inset }
  iframe:not([width-hint]) { width: 300px }
  iframe:not([height-hint]) { height: 150px }
  hidden-input { display: none !important }
  file-input { padding: 1px 6px; border-width: 1px; border-color: #767676; border-radius: 3px; background-color: #efefef; color: black; white-space: nowrap }
  progress { width: 10em; --rf-progress-height: 1em }
  progress[optimum] { width: 5em; --rf-progress-track: #efefef; --rf-meter-optimum: #107c10; --rf-meter-suboptimum: #ffb900; --rf-meter-even-less-good: #d83b01 }
  checkbox::part(box), radio::part(circle) { width: 13px; height: 13px }
  checkbox { margin: 3px 3px 3px 4px }
  radio { margin: 3px 3px 0 5px }
  validation-bubble { display: block; position: fixed; top-layer: true; pointer-events: none; user-select: none; max-width: 300px; padding: 6px 10px; border-width: 1px; border-style: solid; border-color: var(--rf-line, #c4c8d0); border-radius: 4px;
    background-color: var(--rf-popup, #ffffff); color: var(--rf-fg, #20242b); box-shadow: 0 2px 8px rgba(0, 0, 0, 0.25); font-size: 13.333px; line-height: normal; white-space: pre-line; text-align: start }
  number-field::part(value) { text-align: start }
  number-field::part(dec) { order: 1 }
  number-field::part(inc) { order: 2 }
  slider { width: 129px; height: 16px; margin: 2px; box-sizing: content-box }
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

/// The look of the preset's own `video`, a placeholder: a dark box. (A
/// player, rf-video's, draws nothing where it has no picture, as in a
/// browser.)
const VIDEO_STYLES: &str = "
@layer preset-html {
  video { background-color: black }
}
";

/// The look of the text fields when no widgets (rf-widgets) are installed,
/// close to a browser's: a light field with a thin gray border, a little
/// padding and the controls' smaller font. With the widgets, the skin
/// gives the fields their look.
const FIELD_STYLES: &str = "
@layer preset-html {
  input, textarea { padding: 1px 2px; border-width: 1px; border-color: #767676; border-radius: 2px; background-color: white; color: black; font-size: 13.333px }
  textarea { padding: 2px; font-family: mono }
  button { font-size: 13.333px }
}
";

/// Boxes with `display: block` that hold blocks, text and inline elements.
const BLOCKS: &[&str] = &[
    "div", "section", "header", "footer", "nav", "main", "article", "aside", "address", "hgroup", "search", "form", "blockquote", "figure", "ul", "ol", "menu", "li", "dl", "dt", "dd", "body", "html", "head", "table",
    "thead", "tbody", "tfoot", "tr", "td", "th", "hr", "meta",
];
/// Text nodes: they hold text, spans and inline boxes.
const TEXTS: &[&str] = &["p", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "caption", "figcaption", "title", "a", "label"];
/// The nodes that sit in a line of text when they are inside text.
const INLINE_TEXTS: &[&str] = &["a", "label", "button", "text"];
/// The type of the text node made for loose text and inline elements in
/// a box (an anonymous box of CSS).
pub(crate) const ANONYMOUS: &str = "anonymous-text";

/// Is `name` the type of an HTML element of the preset (or of the text it
/// makes for loose text)? Such an element is no containing block of the
/// absolute boxes below it unless it is positioned (containing.rs); in
/// renderfi markup every box is one.
pub(crate) fn is_element(name: &str) -> bool {
    [BLOCKS, TEXTS, INLINE_TEXTS, SPANS, CONTENT_BOX, CONTENT_BOX_BUILTIN].iter().any(|l| l.contains(&name)) || matches!(name, ANONYMOUS | ANONYMOUS_SPAN | "p" | "img" | "button")
}
/// The type of a piece of loose text in an anonymous text.
pub(crate) const ANONYMOUS_SPAN: &str = "anonymous-span";
/// The element types of HTML whose box is the content box by default, as
/// in browsers (`box-sizing: content-box`): every element but `button`,
/// `select`, `meter`, `progress`, `table` and some `input` types (what
/// Chromium's built-in sheet makes `border-box`). Only the types the
/// preset makes itself get it: a widget of rf-widgets (`select`, `dialog`,
/// a checkbox) keeps its box. Outside the preset every type is
/// `border-box`.
const CONTENT_BOX: &[&str] = &[
    "fieldset", "legend", "output", "datalist", "details", "summary", "dialog", "picture", "source", "video", "audio", "noscript", "template", "base", "colgroup", "col", "track", "area", "optgroup", "slot", "iframe", "embed", "object",
    "img",
];
/// The built-in types that are HTML elements too: on a page of the
/// preset they are content boxes (widgets of rf-widgets that are made of
/// an `input` give it `border-box` themselves).
const CONTENT_BOX_BUILTIN: &[&str] = &["span", "b", "i", "code", "input", "textarea"];
/// Rich text spans (`span`, `b`, `i` and `code` are built in).
/// `ruby` has no ruby layout: its `rt` follows the base text in the line,
/// and its `rp` (the parentheses for a browser without ruby) show.
const SPANS: &[&str] = &["strong", "em", "u", "s", "small", "mark", "sub", "sup", "br", "abbr", "cite", "dfn", "var", "kbd", "samp", "del", "ins", "q", "time", "wbr", "bdi", "bdo", "data", "ruby", "rt", "rp", "map"];

/// The state of the preset in one `Ui`.
pub(crate) struct Html {
    /// The types whose content is built like a block's (`html_children`):
    /// the blocks and `button`.
    blocks: FastSet<TypeId>,
    /// The type of `button` (the preset's or the widget of rf-widgets).
    pub(crate) button: Option<TypeId>,
    /// A page said `<link rel="preset" href="html" bindings>`: braces in
    /// the text of the markup loaded from then on (its component files
    /// too) are bindings.
    bindings: bool,
    /// Types that sit in a line of text: the inline text nodes, images and fields.
    inline: FastSet<TypeId>,
    li: TypeId,
    /// The types of `ol` and `ul`: they start the `list-item` counter.
    lists_types: [TypeId; 2],
    /// The type of `menu` when the preset made it (a list, like `ul`).
    /// With rf-widgets `menu` is its popup menu, and `<menu>` of a page
    /// is made as a `ul` (`Ui::html_type`).
    pub(crate) menu: Option<TypeId>,
    /// The types made for form controls of a page without rf-widgets
    /// (`select`, `progress` ...): they are not the widgets, so the next
    /// control is a placeholder too, with its own warning.
    pub(crate) placeholders: FastSet<TypeId>,
    /// `Context::structure_version` when `labels` was made.
    structure: u64,
    /// The table types: table, caption, thead, tbody, tfoot, tr, td, th.
    table: [TypeId; 8],
    /// `Context::structure_version` when the cells were last placed.
    placed: u64,
    colspan: Atom,
    rowspan: Atom,
    /// The atom of `type`: a change of an `<input>`'s type after load
    /// (a binding, `Ui::set`) takes effect (html_elements.rs).
    pub(crate) type_attr: Atom,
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
    /// The validity of the page's fields (html_validity.rs).
    pub(crate) validity: crate::html_validity::Validity,
    /// The class of the scheme the preset gave the root (`light`, `dark`).
    scheme_class: Option<&'static str>,
    /// The page or the app chose the scheme's class itself.
    scheme_chosen: bool,
    /// What `html_nodes` makes of a list of markup children, kept by the
    /// document and the children (`HtmlPlan`): the rows of a `<repeat>`
    /// are built from the same markup again and again.
    plans: FastMap<PlanKey, (Arc<Document>, Arc<[HtmlStep]>)>,
    /// The types when `plans` were made: a new type can change them.
    plans_types: usize,
}

/// One step of building a list of markup children with the HTML preset
/// (`Ui::html_nodes`): the decisions depend on the markup alone, so they
/// are made once for each list.
#[derive(Clone, Debug)]
pub(crate) enum HtmlStep {
    /// An element of its own (a block, a flex or grid item).
    Build(usize),
    /// A run of text and inline elements as one anonymous text.
    Line(Box<[usize]>),
    /// A bare `<text>` alone: a text node of type `0` from markup node `1`.
    Text(Atom, usize),
}

/// The key of a plan: the document, its first child, how many, and `flex`.
type PlanKey = (usize, usize, usize, bool);

/// Most lists of children kept in `Html::plans` (then they are made again).
const PLANS: usize = 4096;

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
        // (the types made from here on are the preset's own)
        let first_own = self.ctx.registry().len() as u32;
        let text = |name: &str| PropDesc::new(name, Kind::String, "");
        let block = [("display", Value::from("block"))];
        let add = |ui: &mut Ui, name: &str, base: &str, doc: &str, defaults: &[(&str, Value)], props: Vec<PropDesc>| {
            if ui.ctx.registry().find(ui.ctx.intern(name)).is_none() {
                // (the names and bases are fixed: this cannot fail)
                let _ = ui.ctx.add_type(name, base, doc, defaults, props);
            }
        };
        // (with rf-widgets, `button` is its widget, and the skin draws the fields)
        let had_widgets = self.ctx.registry().find(self.ctx.intern("button")).is_some();
        // (rf-app-kit's forms have their own `form`)
        let had_form = self.ctx.registry().find(self.ctx.intern("form")).is_some();
        let had_menu = self.ctx.registry().find(self.ctx.intern("menu")).is_some();
        for &name in BLOCKS {
            let props = match name {
                "td" | "th" => vec![text("colspan").with_doc("How many columns the cell takes."), text("rowspan").with_doc("How many rows the cell takes (0: to the end of its row group)."), text("scope")],
                "ul" | "ol" | "li" => {
                    let paint = rf_core::flags::PAINT;
                    let mut props = Vec::new();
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
        add(self, ANONYMOUS_SPAN, "span", "HTML preset: a piece of loose text in an anonymous-text. Selectors do not match it.", &[], Vec::new());
        add(self, ANONYMOUS, "text", "HTML preset: the text node made for loose text and inline elements in a box (an anonymous box of CSS). In a flex or grid container it has no box: its pieces are the items (not in a button whose display is its own).", &[], Vec::new());
        // (as on the web: `object-fit: fill` is the initial value)
        add(self, "img", "image", "HTML preset: an image. Its picture fills the box (object-fit: fill), as on the web.", &[("fit", Value::from("fill"))], vec![text("alt").with_doc("Text for when the image cannot be seen.")]);
        // forms, media, details, dialog (html_elements.rs)
        let had_dialog = self.ctx.registry().find(self.ctx.intern("dialog")).is_some();
        // (with rf-video, `video` is its player)
        let had_video = self.ctx.registry().find(self.ctx.intern("video")).is_some();
        self.html_more_types();

        let find = |ui: &Ui, name: &str| ui.ctx.registry().find(ui.ctx.intern(name));
        let set = |ui: &Ui, names: &[&str]| names.iter().filter_map(|n| find(ui, n)).collect::<FastSet<TypeId>>();
        self.marker_type();
        let (Some(li), Some(ol), Some(ul)) = (find(self, "li"), find(self, "ol"), find(self, "ul")) else { return };
        let Ok(table) = ["table", "caption", "thead", "tbody", "tfoot", "tr", "td", "th"].map(|n| find(self, n).ok_or(())).into_iter().collect::<Result<Vec<_>, ()>>() else { return };
        let mut inline = set(self, INLINE_TEXTS);
        inline.extend(set(self, &["img", "image", "svg", "input", "textarea", "select", "output", "file-input", "progress", "meter", "iframe", "embed"]));
        let menu = if had_menu { None } else { find(self, "menu") };
        let mut blocks = set(self, BLOCKS);
        if had_menu
            && let Some(m) = find(self, "menu")
        {
            blocks.remove(&m); // (the widget builds its content itself)
        }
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
            menu,
            placeholders: FastSet::default(),
            structure: u64::MAX,
            table: [table[0], table[1], table[2], table[3], table[4], table[5], table[6], table[7]],
            placed: u64::MAX,
            colspan: self.ctx.intern("colspan"),
            rowspan: self.ctx.intern("rowspan"),
            type_attr: self.ctx.intern("type"),
            label: find(self, "label"),
            labels: Vec::new(),
            own_form,
            form: find(self, "form"),
            lists: Vec::new(),
            meter_min: Vec::new(),
            autofocus: None,
            first: Vec::new(),
            scheme_root: NodeId::NULL,
            validity: Default::default(),
            scheme_class: None,
            scheme_chosen: false,
            bindings: false,
            plans: FastMap::default(),
            plans_types: 0,
        }));
        let mut styles = if had_dialog { STYLES.to_string() } else { format!("{STYLES}{DIALOG_STYLES}") };
        if !had_widgets {
            styles.push_str(FIELD_STYLES);
        }
        if !had_video {
            styles.push_str(VIDEO_STYLES);
        }
        styles.push_str(&self.html_content_box(first_own));
        let (sheet, _) = rf_markup::parse_stylesheet_partial(&styles);
        self.sheets.insert(0, (SHEET.to_string(), Arc::new(sheet)));
        // (its `input` is the text field: it names types, as a skin does;
        // the widgets made of an `<input>` have their own rules)
        self.set_types_only_stylesheet(SHEET);
        self.rebuild_style_index();
        // (the page is white, or the color of body: frame.rs, `Canvas`)
        let body = self.type_of("body");
        self.frame.set_canvas_body(body);
    }

    /// The rules of `box-sizing` of the preset's sheet: the HTML element
    /// types the preset made (their ids are above `first_own`) and the
    /// built-in HTML types are content boxes, as in browsers, and so are
    /// `::before` and `::after`. In the preset's layer, so a rule of the
    /// page (`*, *::before, *::after { box-sizing: border-box }`) wins.
    fn html_content_box(&self, first_own: u32) -> String {
        let own = |name: &str| name != "table" && self.type_of(name).is_some_and(|t| t.0 > first_own);
        let names: Vec<&str> = BLOCKS.iter().chain(TEXTS).chain(SPANS).chain(CONTENT_BOX).copied().filter(|n| own(n)).chain(CONTENT_BOX_BUILTIN.iter().copied()).collect();
        // (`::before` by its name: a selector without it does not match
        // the node of one, not even its tag)
        format!("\n@layer preset-html {{\n  {}, ::before, ::after {{ box-sizing: content-box }}\n  input[type=search] {{ box-sizing: border-box }}\n}}\n", names.join(", "))
    }

    /// True when [`Ui::use_html_preset`] was called (or markup asked for it).
    pub fn html_preset(&self) -> bool {
        cfg!(feature = "html-preset") && self.html.is_some()
    }

    /// Braces in the text of HTML markup are bindings (a page said
    /// `<link rel="preset" href="html" bindings>`).
    pub(crate) fn html_bindings(&self) -> bool {
        self.html.as_ref().is_some_and(|h| h.bindings)
    }

    /// From now on braces in the text of HTML markup are bindings.
    pub(crate) fn set_html_bindings(&mut self) {
        if let Some(h) = self.html.as_mut() {
            h.bindings = true;
        }
    }

    /// A node for an element of an HTML page that no type has (`x-foo`,
    /// a typo): the first one makes a type of its name, inline like a span
    /// (HTML's HTMLUnknownElement), so `x-foo { display: block }` styles
    /// it. None without the preset, in a sandboxed document, or for a name
    /// that cannot be a type. `control`: a form control that needs a widget
    /// of rf-widgets that is not there; its type takes the control's
    /// attributes.
    pub(crate) fn html_unknown_element(&mut self, tag: &str, control: bool) -> Option<NodeId> {
        if !self.html_preset() || self.sandbox.building.is_some() {
            return None;
        }
        if self.type_of(tag).is_none() {
            let props = if control { ["max", "min", "low", "high", "optimum", "size"].iter().map(|n| PropDesc::new(n, Kind::String, "")).collect() } else { Vec::new() };
            let doc = if control { "HTML preset: a form control whose widget (rf-widgets) is not registered: inline, like a span, and shows nothing of the control." } else { "HTML preset: an element that HTML and the app do not define (HTMLUnknownElement): inline, like a span." };
            // (a content box, as an element of HTML is: see `CONTENT_BOX`;
            // the controls, `select`, `progress` and `meter`, are border boxes)
            let defaults = if control { Vec::new() } else { vec![("box-sizing", Value::from("content-box"))] };
            let ty = self.ctx.add_type(tag, "span", doc, &defaults, props).ok()?;
            if control
                && let Some(h) = self.html.as_mut()
            {
                h.placeholders.insert(ty);
            }
        }
        self.ctx.create(tag).ok()
    }

    fn type_of(&self, tag: &str) -> Option<TypeId> {
        self.ctx.lookup_atom(tag).and_then(|a| self.ctx.registry().find(a))
    }

    pub(crate) fn is_span_type(&self, ty: TypeId) -> bool {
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
    /// `node` (see [`Ui::html_nodes`]).
    pub(crate) fn html_children(&mut self, doc: &Arc<Document>, i: usize, node: NodeId, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) {
        // a button is a flex row: each box in it (an icon, say) is an item
        // of its own, and only text and spans flow together
        let flex = self.html.as_ref().is_some_and(|h| h.button.is_some() && self.ctx.node(node).map(|n| n.ty) == h.button);
        let kids = doc.nodes[i].children.clone();
        for child in self.html_nodes(doc, &kids, flex, errors, created) {
            let _ = self.ctx.append_child(node, child);
        }
    }

    /// Build the markup nodes `kids` (the content of a block, or of a
    /// `<show>` or a row of a `<repeat>`, which have no box). Blocks are
    /// nodes of their own. A run of text and inline elements with text in
    /// it becomes one anonymous text node, so it flows in lines. In a run
    /// without text every element is a node of its own (a flex or grid
    /// item, or a block), a span with words in an anonymous text of its
    /// own (a span with only boxes in it is a node of its own); a run with
    /// a picture, a field or a button in it is one line too (they are
    /// atomic inline boxes, also without words). In a
    /// flex or grid container the anonymous text has no box: its pieces
    /// are items (frame.rs, CSS blockification). `flex`: the inline boxes
    /// (links, images, fields) are items of their own too (a button).
    pub(crate) fn html_nodes(&mut self, doc: &Arc<Document>, kids: &[usize], flex: bool, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) -> Vec<NodeId> {
        let plan = self.html_plan(doc, kids, flex);
        let mut out = Vec::with_capacity(plan.len());
        for step in plan.iter() {
            match step {
                HtmlStep::Build(c) => out.extend(self.build_element(doc, *c, errors, created)),
                HtmlStep::Line(run) => out.extend(self.html_line(doc, run, flex, errors, created)),
                HtmlStep::Text(ty, c) => {
                    let text = match &doc.nodes[*c].kind {
                        NodeKind::Text(t) => t.as_str(),
                        NodeKind::Element { .. } => "",
                    };
                    out.extend(self.html_text(*ty, text, doc, *c, errors, created));
                }
            }
        }
        out
    }

    /// The steps of [`Ui::html_nodes`] for `kids` of `doc`: made once for
    /// each list of children (the children of an element, the content of
    /// a row) and kept (`Html::plans`). Not kept while a sandboxed
    /// document is built (its unknown elements are spans another way).
    fn html_plan(&mut self, doc: &Arc<Document>, kids: &[usize], flex: bool) -> Arc<[HtmlStep]> {
        // (a list of children is known by its first: a node has one parent)
        let Some(&first) = kids.first() else { return Arc::from([]) };
        let key = (Arc::as_ptr(doc) as usize, first, kids.len(), flex);
        let types = self.ctx.registry().len();
        let keep = self.sandbox.building.is_none();
        if keep && let Some(h) = self.html.as_mut() {
            if h.plans_types != types || h.plans.len() > PLANS {
                h.plans.clear();
                h.plans_types = types;
            }
            if let Some((_, plan)) = h.plans.get(&key) {
                return plan.clone();
            }
        }
        let plan: Arc<[HtmlStep]> = self.html_steps(doc, kids, flex).into();
        if keep && let Some(h) = self.html.as_mut() {
            // (the document is kept with the plan: its address is not
            // another document's while the plan is there)
            h.plans.insert(key, (doc.clone(), plan.clone()));
        }
        plan
    }

    /// Work out the steps of [`Ui::html_plan`].
    fn html_steps(&self, doc: &Document, kids: &[usize], flex: bool) -> Vec<HtmlStep> {
        let mut out = Vec::new();
        let blank = |c: usize| matches!(&doc.nodes[c].kind, NodeKind::Text(t) if t.trim_ascii().is_empty());
        let mut k = 0;
        while k < kids.len() {
            if !self.html_inline_at(doc, kids, k, flex) {
                out.push(HtmlStep::Build(kids[k]));
                k += 1;
                continue;
            }
            let (run, end) = self.html_run(doc, kids, k, flex);
            k = end;
            if self.html_line_run(doc, run) {
                out.push(HtmlStep::Line(run.into()));
            } else {
                for &c in run.iter().filter(|&&c| !blank(c)) {
                    let NodeKind::Element { tag, .. } = &doc.nodes[c].kind else { continue };
                    // (a span with no text in it, only boxes, is a box: a
                    // `position: absolute` one then places against its
                    // parent, as on the web, and adds nothing to a line)
                    if self.html_span(tag) && has_words(doc, c) {
                        out.push(HtmlStep::Line(Box::new([c])));
                    } else if let Some((c, _)) = self.html_bare_text(doc, c) {
                        // (a bare `<text>` alone is the text node loose
                        // text alone is)
                        let ty = if flex { atoms::TEXT } else { self.ctx.intern(ANONYMOUS) };
                        out.push(HtmlStep::Text(ty, c));
                    } else {
                        out.push(HtmlStep::Build(c));
                    }
                }
            }
        }
        out
    }

    /// A bare `<text>` of the HTML preset (no attributes, only text in
    /// it): it is text, as loose text is. The markup node of its text (or
    /// of the element when it is empty) and the text.
    pub(crate) fn html_bare_text<'d>(&self, doc: &'d Document, i: usize) -> Option<(usize, &'d str)> {
        if !self.html_preset() {
            return None;
        }
        let NodeKind::Element { tag, attrs } = &doc.nodes[i].kind else { return None };
        if tag != "text" || !attrs.is_empty() {
            return None;
        }
        match doc.nodes[i].children.as_slice() {
            [] => Some((i, "")),
            &[c] => match &doc.nodes[c].kind {
                NodeKind::Text(t) => Some((c, t.as_str())),
                NodeKind::Element { .. } => None,
            },
            _ => None,
        }
    }

    /// Is markup node `c` a part of a run of text and inline elements in
    /// a block (`flex`: a button, where only text and spans are)? A bare
    /// `<repeat>` or `<show>` is when all it holds is (white space between
    /// blocks is no inline content): its rows stand in its place. (One
    /// that holds blocks and inline content is when it stands beside
    /// words: [`Ui::html_inline_at`].)
    fn html_inline(&self, doc: &Document, c: usize, flex: bool) -> bool {
        match &doc.nodes[c].kind {
            NodeKind::Text(_) => true,
            NodeKind::Element { .. } if bare_template(doc, c) => {
                let blank = |k: &usize| matches!(&doc.nodes[*k].kind, NodeKind::Text(t) if t.trim_ascii().is_empty());
                doc.nodes[c].children.iter().all(|k| blank(k) || self.html_inline(doc, *k, flex))
            }
            NodeKind::Element { tag, .. } => self.html_span(tag) || (!flex && self.type_of(tag).is_some_and(|t| self.html.as_ref().is_some_and(|h| h.inline.contains(&t)))),
        }
    }

    /// [`Ui::html_inline`] of `kids[k]`, in its place among `kids`. A bare
    /// template that holds blocks and inline content is a piece of the
    /// line when it stands beside words (text, or an inline element with
    /// words, before or after it): a block in it that is shown stands on a
    /// line of its own in that line, by the display it has then (frame.rs:
    /// a block in an inline; gap 150), so the line does not split while
    /// the template shows nothing. Elsewhere it is a block, and its rows
    /// are the content of a block: its blocks stay blocks, its inline
    /// content makes lines of its own (gap 400).
    fn html_inline_at(&self, doc: &Document, kids: &[usize], k: usize, flex: bool) -> bool {
        let c = kids[k];
        if flex || !bare_template(doc, c) || self.html_inline(doc, c, flex) {
            return self.html_inline(doc, c, flex);
        }
        let blank = |k: usize| matches!(&doc.nodes[k].kind, NodeKind::Text(t) if t.trim_ascii().is_empty());
        if !doc.nodes[c].children.iter().any(|&x| !blank(x) && self.html_inline(doc, x, flex)) {
            return false;
        }
        let words = |x: usize| self.html_inline(doc, x, flex) && self.html_words(doc, x);
        let before = kids[..k].iter().rev().copied().find(|&x| !blank(x));
        let after = kids[k + 1..].iter().copied().find(|&x| !blank(x));
        before.is_some_and(words) || after.is_some_and(words)
    }

    /// Is an element with tag `tag` a span: a span type, or an element no
    /// type has (it becomes a span: `html_unknown_element`)?
    fn html_span(&self, tag: &str) -> bool {
        match self.type_of(tag) {
            Some(t) => self.is_span_type(t),
            None => self.sandbox.building.is_none(),
        }
    }

    /// The run of inline nodes in `kids` that starts at `k`, without the
    /// space at its ends (it shows nothing at the ends of a line), and
    /// the index after it.
    fn html_run<'k>(&self, doc: &Document, kids: &'k [usize], k: usize, flex: bool) -> (&'k [usize], usize) {
        let blank = |c: usize| matches!(&doc.nodes[c].kind, NodeKind::Text(t) if t.trim_ascii().is_empty());
        let end = (k..kids.len()).find(|&e| !self.html_inline_at(doc, kids, e, flex)).unwrap_or(kids.len());
        let mut run = &kids[k..end];
        while run.first().is_some_and(|&c| blank(c)) {
            run = &run[1..];
        }
        while run.last().is_some_and(|&c| blank(c)) {
            run = &run[..run.len() - 1];
        }
        (run, end)
    }

    /// Is the run `run` of inline nodes one line of text? It is when it
    /// has loose text or a `<text>` in it, words beside other nodes (a
    /// span or a link with words: on the web they all share the line), a
    /// picture, a field or a button (an atomic inline box: it sits in a
    /// line also without words, as wide as it wants, at the start; boxes
    /// like it share the line), a bare template with words or such a
    /// box in it (its rows share the line too, however many there are),
    /// or an empty span (see [`Ui::html_empty_inline`]: it may be an
    /// inline-block, which the markup does not tell).
    fn html_line_run(&self, doc: &Document, run: &[usize]) -> bool {
        let members = run.iter().filter(|&&c| !matches!(&doc.nodes[c].kind, NodeKind::Text(t) if t.trim_ascii().is_empty())).count();
        let text = |c: usize| match &doc.nodes[c].kind {
            NodeKind::Text(t) => !t.trim_ascii().is_empty(),
            NodeKind::Element { tag, .. } => tag == "text" || (bare_template(doc, c) && self.html_words(doc, c)),
        };
        run.iter().any(|&c| text(c) || self.html_atomic(doc, c) || self.html_empty_inline(doc, c)) || (members >= 2 && run.iter().any(|&c| self.html_words(doc, c)))
    }

    /// Is markup node `c` a span or a link with nothing in it but white
    /// space, atomic inline boxes and such spans (also in bare templates)?
    /// It is a piece of a line:
    /// with `display: inline-block` (`inline-flex`, `inline-grid`) it is an
    /// atomic inline box that sits in the line with the strut, beside the
    /// boxes next to it, and the line breaks around it (gap 602). With
    /// `display: inline` and no room at its sides it makes no line (frame.rs:
    /// `measure_text`), and out of the flow it takes no room in the line.
    fn html_empty_inline(&self, doc: &Document, c: usize) -> bool {
        let NodeKind::Element { tag, .. } = &doc.nodes[c].kind else { return false };
        if bare_template(doc, c) || tag == "text" || !(tag == "a" || tag == "label" || self.html_span(tag)) {
            return false;
        }
        self.html_no_words_in(doc, c)
    }

    /// Is all that markup node `c` holds white space, atomic inline boxes,
    /// empty spans and bare templates of these (a `<repeat>` that holds
    /// nothing, say)?
    fn html_no_words_in(&self, doc: &Document, c: usize) -> bool {
        doc.nodes[c].children.iter().all(|&k| match &doc.nodes[k].kind {
            NodeKind::Text(t) => t.trim_ascii().is_empty(),
            NodeKind::Element { .. } if bare_template(doc, k) => self.html_no_words_in(doc, k),
            NodeKind::Element { .. } => self.html_atomic(doc, k) || self.html_empty_inline(doc, k),
        })
    }

    /// Is markup node `c` an atomic inline box (a picture, a field, a
    /// button), or a bare template with one in it?
    fn html_atomic(&self, doc: &Document, c: usize) -> bool {
        match &doc.nodes[c].kind {
            NodeKind::Element { .. } if bare_template(doc, c) => doc.nodes[c].children.iter().any(|&k| self.html_atomic(doc, k)),
            NodeKind::Element { tag, .. } => tag != "a" && tag != "label" && tag != "text" && self.type_of(tag).is_some_and(|t| !self.is_span_type(t) && self.html.as_ref().is_some_and(|h| h.inline.contains(&t))),
            NodeKind::Text(_) => false,
        }
    }

    /// Does markup node `c` bring words to a line: text, a `<text>`, a
    /// span or a link with words, or a bare template with one of these?
    fn html_words(&self, doc: &Document, c: usize) -> bool {
        match &doc.nodes[c].kind {
            NodeKind::Text(t) => !t.trim_ascii().is_empty(),
            NodeKind::Element { .. } if bare_template(doc, c) => doc.nodes[c].children.iter().any(|&k| self.html_words(doc, k)),
            NodeKind::Element { tag, .. } if tag == "text" => true,
            NodeKind::Element { tag, .. } => (tag == "a" || tag == "label" || self.html_span(tag)) && has_words(doc, c),
        }
    }

    /// Where the rows of the bare `<repeat>` or `<show>` `i` of `doc` are
    /// built (see [`crate::data::Template::host`]): the tag of the text
    /// they are pieces of (a `p`, a `span`, or `anonymous-text` when the
    /// template is in a line of text of a block), else the tag of the
    /// element it is in. Through other bare templates; at the top of a
    /// template's own document, the host of the row being built.
    pub(crate) fn template_host(&self, doc: &Document, i: usize) -> Option<String> {
        let Some(p) = doc.nodes[i].parent else { return self.data.row_host.clone() };
        let NodeKind::Element { tag, .. } = &doc.nodes[p].kind else { return None };
        if !self.html_preset() {
            return Some(tag.clone());
        }
        let in_line = |kids: &[usize], flex: bool| {
            let Some(k) = kids.iter().position(|&c| c == i) else { return false };
            if !self.html_inline_at(doc, kids, k, flex) {
                return false;
            }
            let start = (0..k).rev().find(|&s| !self.html_inline_at(doc, kids, s, flex)).map_or(0, |s| s + 1);
            self.html_line_run(doc, self.html_run(doc, kids, start, flex).0)
        };
        if bare_template(doc, p) {
            let host = self.template_host(doc, p);
            if host.as_deref().is_some_and(|t| self.html_text_host(t)) {
                return host;
            }
            // (the rows of `p` are built as the content of a block)
            return if in_line(&doc.nodes[p].children, false) { Some(ANONYMOUS.into()) } else { host };
        }
        let Some(h) = self.html.as_deref() else { return Some(tag.clone()) };
        if let Some(t) = self.type_of(tag)
            && h.blocks.contains(&t)
            && in_line(&doc.nodes[p].children, h.button == Some(t))
        {
            return Some(ANONYMOUS.into());
        }
        Some(tag.clone())
    }

    /// One text node for the markup nodes `run` (text and inline
    /// elements): an anonymous text with the run as its pieces, or with
    /// the text when it is text alone (in a button (`flex`) a plain text
    /// node, its label). Selectors do not see an anonymous text: loose
    /// text is no element on the web.
    fn html_line(&mut self, doc: &Arc<Document>, run: &[usize], flex: bool, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) -> Option<NodeId> {
        if let [c] = run
            && let NodeKind::Text(t) = &doc.nodes[*c].kind
        {
            let ty = if flex { atoms::TEXT } else { self.ctx.intern(ANONYMOUS) };
            return self.html_text(ty, t, doc, *c, errors, created);
        }
        let anonymous = self.ctx.intern(ANONYMOUS);
        let line = self.html_text(anonymous, "", doc, run[0], errors, created)?;
        let last = run.len() - 1;
        for (n, &c) in run.iter().enumerate() {
            let mut pieces = Vec::new();
            match &doc.nodes[c].kind {
                NodeKind::Text(t) => {
                    // (text read as HTML has its spaces collapsed along the
                    // flow already, as in CSS: a `<pre>` keeps its own)
                    let t = if n == 0 && !doc.html { t.trim_ascii_start() } else { t };
                    let t = if n == last && !doc.html { t.trim_ascii_end() } else { t };
                    let piece = self.ctx.intern(ANONYMOUS_SPAN);
                    pieces.extend(self.html_text(piece, t, doc, c, errors, created));
                }
                NodeKind::Element { .. } => pieces.extend(self.build_element(doc, c, errors, created)),
            }
            for p in pieces {
                let _ = self.ctx.append_child(line, p);
            }
        }
        Some(line)
    }

    /// Is an element with tag `tag` a text of the HTML preset (a `p`, an
    /// `h1`, an `a` ...) or a span (a `span`, a `b` ...): its children are
    /// pieces of its text?
    pub(crate) fn html_text_host(&self, tag: &str) -> bool {
        let Some(t) = self.type_of(tag) else { return false };
        let text = self.ctx.registry().find(atoms::TEXT);
        self.is_span_type(t) || text.is_some_and(|k| self.ctx.registry().is_a(t, k))
    }

    /// The markup nodes `kids` built as pieces of a text (the rows of a
    /// `<repeat>` in a `p`): elements as they are, loose text as anonymous
    /// pieces (white space alone is no piece).
    pub(crate) fn html_pieces(&mut self, doc: &Arc<Document>, kids: &[usize], errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) -> Vec<NodeId> {
        let mut out = Vec::new();
        for &c in kids {
            match &doc.nodes[c].kind {
                NodeKind::Text(t) if t.trim_ascii().is_empty() => {}
                NodeKind::Text(t) => {
                    let piece = self.ctx.intern(ANONYMOUS_SPAN);
                    out.extend(self.html_text(piece, t, doc, c, errors, created));
                }
                NodeKind::Element { .. } => out.extend(self.build_element(doc, c, errors, created)),
            }
        }
        out
    }

    fn html_text(&mut self, ty: Atom, text: &str, doc: &Arc<Document>, i: usize, errors: &mut Vec<Diagnostic>, created: &mut Vec<NodeId>) -> Option<NodeId> {
        self.text_child(ty, text, doc, i, errors, created)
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
        if h.lists_types.contains(&ty) || h.menu == Some(ty) {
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
        } else if ty == h.li
            && let Some(v) = number("value")
            && !ops.set.iter().any(|o| o.name == "list-item")
        {
            ops.set.push(rf_markup::CounterOp { name: "list-item".into(), value: Some(v), reversed: false });
        }
    }

    /// After an update: the page's scheme, the labels and the forms follow
    /// the tree. True when something changed (the caller updates again).
    /// The labels are found again only when the tree's structure changed.
    pub(crate) fn html_sync(&mut self) -> bool {
        let Some(mut h) = self.html.take() else { return false };
        let version = self.ctx.structure_version();
        let scanned = version != h.structure;
        if scanned {
            h.labels = self.html_labels(h.label);
            h.structure = version;
        }
        let mut changed = false;
        changed |= self.light_page(&mut h);
        let focus = h.autofocus.take();
        self.html = Some(h);
        if scanned {
            // the fields and buttons of forms send their actions (html_forms.rs)
            changed |= self.html_wire_forms();
        }
        if let Some(f) = focus {
            self.focus(Some(f));
        }
        // the validation bubble follows its field, or goes (html_validity.rs)
        changed |= self.html_bubble_sync();
        changed
    }

    /// A page of the preset is light, like a browser's page: its root gets
    /// the class `light` (the widgets' light colors), or `dark` when the
    /// page's color scheme is dark (`color-scheme: dark` on the root, or
    /// `light dark` and the app is dark), so every form control follows
    /// it as in a browser. Not when the page or the app chose a side with
    /// the class `dark` or `light` (`skin::set_scheme` does). When the
    /// page writes the root's class again without either (a bound
    /// `class`), the class of the scheme is added again.
    fn light_page(&mut self, h: &mut Html) -> bool {
        let Some(root) = self.ctx.root() else { return false };
        if root != h.scheme_root {
            h.scheme_root = root;
            h.scheme_class = None;
            h.scheme_chosen = self.has_class(root, "dark") || self.has_class(root, "light");
        }
        // (a class of ours that is gone: the app chose a side when the
        // root has `dark` or `light` now; else the page wrote its class
        // again, a binding `class={theme}`, and ours comes back. Read with
        // no allocation, this runs after every update.)
        let has = |c: &str| self.ctx.get_set(root, atoms::CLASS).and_then(Value::as_str).is_some_and(|s| s.split_whitespace().any(|x| x == c));
        if h.scheme_class.is_some_and(|c| !has(c)) {
            if has("dark") || has("light") {
                h.scheme_chosen = true;
            } else {
                h.scheme_class = None;
            }
        }
        if h.scheme_chosen {
            return false;
        }
        let app_dark = self.preferred_color_scheme() == crate::ColorScheme::Dark;
        let dark = self.frame.layout(root).map(|l| &l.style.text).is_some_and(|t| if t.rare != 0 { t.rare().dark(app_dark) } else { app_dark });
        let want = if dark { "dark" } else { "light" };
        if h.scheme_class == Some(want) {
            return false;
        }
        if let Some(old) = h.scheme_class {
            let _ = self.remove_class(root, old);
        }
        h.scheme_class = Some(want);
        self.add_class(root, want).is_ok()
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

}

/// Is there text that shows (not only spaces) in markup node `i`?
/// Is markup element `i` a `<repeat>` or a `<show>` with no box (no
/// class, id or style): its rows stand in its place.
fn bare_template(doc: &Document, i: usize) -> bool {
    match &doc.nodes[i].kind {
        NodeKind::Element { tag, attrs } => (tag == "repeat" || tag == "show") && !attrs.iter().any(|a| matches!(a.name.as_str(), "class" | "id" | "style")),
        NodeKind::Text(_) => false,
    }
}

fn has_words(doc: &Document, i: usize) -> bool {
    match &doc.nodes[i].kind {
        NodeKind::Text(t) => !t.trim_ascii().is_empty(),
        NodeKind::Element { .. } => doc.nodes[i].children.iter().any(|&c| has_words(doc, c)),
    }
}
