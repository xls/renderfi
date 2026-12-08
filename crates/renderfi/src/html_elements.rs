//! The HTML preset's form, media and interactive elements, and the
//! attributes HTML writes its own way (see html.rs for the rest).
//!
//! - Form controls: `input` by its `type` (a text field, or a widget of
//!   rf-widgets: checkbox, radio, slider, number-field, date-picker,
//!   time-picker, color-picker), `select`, `progress` and `meter`
//!   (rf-widgets' progress bar), `output`, `fieldset` and `legend`,
//!   `datalist` (the suggestions of a combo-box), `input type="file"` (a
//!   button that sends `html:file`) and `type="hidden"`.
//! - `details` and `summary` (html_forms.rs opens and closes them),
//!   `dialog` (rf-widgets' dialog, or a plain box that shows while `open`),
//!   `picture` and `source`, `video` and `audio` (a placeholder that shows
//!   the poster), and inline `<svg>` written as markup.
//! - Elements a browser does not show (`noscript`, `template`, `base`,
//!   `colgroup`, `col`, `track`, `area`, `optgroup`), `slot` (no box),
//!   and `iframe`, `embed` and `object`, which show no other document: an
//!   empty box, or the fallback content, with a warning.
//! - Global attributes: `data-*`, `aria-*` (also mapped onto the
//!   accessibility properties), `role`, `title`, `hidden`, `tabindex`,
//!   `autofocus`, `name`; `maxlength` and `minlength`.

use crate::{Diagnostic, Kind, NodeId, PropDesc, Ui, Value, atoms};
use rf_markup::{Attr, AttrValue, Document, NodeKind};
use std::sync::Arc;

/// Attributes every node of an HTML page keeps as text (see
/// `Context::allow_free_attribute`), besides `data-*` and `aria-*`.
const FREE: &[&str] = &["title", "hidden", "name", "value", "type", "autocomplete", "inputmode", "enterkeyhint", "spellcheck", "translate", "form", "list", "accept", "multiple", "loading", "decoding", "crossorigin", "referrerpolicy", "rel", "download", "datetime", "cite", "tabindex", "autofocus", "autocapitalize", "autocorrect", "writingsuggestions", "virtualkeyboardpolicy", "dirname", "novalidate"];

/// The image formats the image decoders read (`<source type>`).
const IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/jpg", "image/gif", "image/webp", "image/bmp", "image/svg+xml", "image/x-icon", "image/vnd.microsoft.icon"];

/// The rf-widgets action that starts a tooltip (`widget:tip`).
const TIP: &str = "widget:tip";

/// The presentation attributes of an `<svg>` that are CSS of its box and
/// may hold `var()` (see `Ui::svg_hint`). `fill`, `stroke` and the other
/// paint attributes are the picture's: it reads `var()` itself.
pub(crate) const SVG_HINTS: [&str; 5] = ["color", "opacity", "visibility", "overflow", "display"];

/// HTML's boolean attributes: their presence is true, whatever the value
/// (`disabled=""`, `disabled="disabled"`).
pub(crate) fn is_boolean_attr(name: &str) -> bool {
    matches!(
        name,
        "allowfullscreen"
            | "async"
            | "autofocus"
            | "autoplay"
            | "checked"
            | "controls"
            | "default"
            | "defer"
            | "disabled"
            | "formnovalidate"
            | "hidden"
            | "inert"
            | "ismap"
            | "itemscope"
            | "loop"
            | "multiple"
            | "muted"
            | "nomodule"
            | "novalidate"
            | "open"
            | "playsinline"
            | "readonly"
            | "required"
            | "reversed"
            | "selected"
    )
}

/// Input types that are a text field, with a pattern the whole text must
/// match when the type asks for one (for form validation, rf-app-kit).
/// (`email` and `url` have their own rules, which no pattern can say:
/// `Ui::field_rule` checks them by the type.)
/// Is `pattern` the one an input type gives a text field (`month`, `week`
/// ...), not one the page wrote?
pub(crate) fn is_type_pattern(pattern: &str) -> bool {
    !pattern.is_empty() && TYPED.iter().any(|t| text_type(t) == Some(pattern))
}

fn text_type(t: &str) -> Option<&'static str> {
    Some(match t {
        "text" | "search" | "tel" | "password" | "number" | "email" | "url" => "",
        // (no widget for these yet: a text field in the ISO form)
        "month" => "[0-9][0-9][0-9][0-9]-[0-9][0-9]",
        "week" => "[0-9][0-9][0-9][0-9]-W[0-9][0-9]",
        "datetime-local" => "[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]:[0-9][0-9](:[0-9][0-9])?",
        // (without rf-widgets: a text field, see `html_type`)
        "date" => "[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]",
        "time" => "[0-9][0-9]:[0-9][0-9](:[0-9][0-9])?",
        "color" => "#[0-9a-fA-F][0-9a-fA-F][0-9a-fA-F][0-9a-fA-F][0-9a-fA-F][0-9a-fA-F]",
        _ => return None,
    })
}

/// The text types whose pattern comes from the type (see `text_type`).
const TYPED: [&str; 6] = ["month", "week", "datetime-local", "date", "time", "color"];

/// The `role` HTML allows, as the closest role of the engine (None: the
/// role is not known).
fn map_role(role: &str) -> Option<&'static str> {
    const SAME: &[&str] = &[
        "none", "button", "heading", "textbox", "checkbox", "switch", "slider", "spinbutton", "combobox", "listbox", "option", "list", "listitem", "tab", "tablist", "tabpanel", "menubar", "menu", "menuitem", "dialog", "alertdialog", "status", "alert", "tooltip", "group",
        "toolbar", "tree", "treeitem", "radio", "radiogroup", "progressbar", "separator", "link", "navigation", "region", "complementary", "searchbox", "table", "grid", "treegrid", "row", "cell", "gridcell", "columnheader", "rowheader", "math",
    ];
    if let Some(&r) = SAME.iter().find(|&&r| r == role) {
        return Some(r);
    }
    Some(match role {
        "presentation" => "none",
        "img" | "figure" => "image",
        "menuitemcheckbox" | "menuitemradio" => "menuitem",
        "main" | "banner" | "contentinfo" | "form" | "search" | "article" | "document" | "application" => "region",
        "note" | "rowgroup" | "directory" | "term" | "definition" => "group",
        "feed" => "list",
        "log" | "marquee" | "timer" => "status",
        "meter" | "scrollbar" => "progressbar",
        "text" => "text",
        _ => return None,
    })
}

impl Ui {
    /// The preset's types for forms, media and interactive elements (see
    /// the module docs). A name that is already a type (a widget of
    /// rf-widgets) keeps it.
    pub(crate) fn html_more_types(&mut self) {
        let text = |name: &str| PropDesc::new(name, Kind::String, "");
        let flag = |name: &str| PropDesc::new(name, Kind::Bool, false);
        let add = |ui: &mut Ui, name: &str, base: &str, doc: &str, defaults: &[(&str, Value)], props: Vec<PropDesc>| {
            if ui.ctx.registry().find(ui.ctx.intern(name)).is_none() {
                let _ = ui.ctx.add_type(name, base, doc, defaults, props);
            }
        };
        let block = || ("display", Value::from("block"));
        add(self, "fieldset", "box", "HTML preset: a group of form fields with a frame; its legend names it.", &[block(), ("role", Value::from("group"))], vec![]);
        add(self, "legend", "text", "HTML preset: the title of a fieldset.", &[], vec![]);
        add(self, "validation-bubble", "text", "HTML preset: the bubble that says why a form was not sent, under its first wrong field. Made by the preset (html_validity.rs).", &[("role", Value::from("alert"))], vec![]);
        add(self, "output", "text", "HTML preset: the result of a calculation, as text.", &[("role", Value::from("status"))], vec![text("for")]);
        add(self, "datalist", "box", "HTML preset: suggestions for an input with list=\"id\" (with rf-widgets the input is a combo-box with these options).", &[("display", Value::from("none"))], vec![]);
        add(self, "details", "box", "HTML preset: content that opens and closes; its summary is the title. A click on the summary toggles `open` and sends on-toggle (event 'toggle').", &[block(), ("role", Value::from("group"))], vec![
            flag("open").with_doc("The content shows."),
            text("on-toggle").with_doc("Action name sent (event 'toggle') when the user opens or closes it. Default: the action 'toggle'."),
        ]);
        add(self, "summary", "text", "HTML preset: the title of a details element; a click opens or closes it.", &[("focusable", Value::Bool(true)), ("role", Value::from("button")), ("on-click", Value::from(crate::html_forms::SUMMARY))], vec![]);
        // (with rf-widgets, `dialog` is its widget: the same `open` and `modal`)
        add(self, "dialog", "box", "HTML preset: a box that shows while `open` is set; with `modal` it is a focus scope over a dimmed page (showModal), and Escape closes it.", &[block(), ("role", Value::from("dialog")), ("on-dismiss", Value::from(crate::html_forms::DIALOG_CLOSE))], vec![
            flag("open").with_doc("The dialog shows."),
            text("on-close").with_doc("Action name sent (event 'close') when Escape closes a modal dialog."),
            text("closedby").with_doc("What closes it: any (Escape and a press outside), closerequest (Escape) or none. Default: closerequest when modal, else none (as a browser's showModal and show)."),
        ]);
        add(self, "picture", "box", "HTML preset: an img with sources to choose from; the first source with a known image type gives the img its src.", &[("display", Value::from("contents"))], vec![]);
        add(self, "source", "box", "HTML preset: one choice of a picture (srcset, type, media). Not shown.", &[("display", Value::from("none"))], vec![text("srcset"), text("type"), text("media"), text("sizes"), text("src")]);
        let media = |what: &str| format!("HTML preset: a placeholder for {what}. Media is not played yet: it shows the poster (or a dark box).");
        for (name, what) in [("video", "a video"), ("audio", "a sound")] {
            add(self, name, "box", &media(what), &[block(), ("role", Value::from("image"))], vec![
                text("src"), text("poster"), flag("controls"), flag("autoplay"), flag("loop"), flag("muted"), text("preload"), flag("playsinline"),
            ]);
        }
        add(self, "file-input", "text", "HTML preset: <input type=\"file\">. A button that sends the action 'html:file'; the app opens the file dialog (rf-app: HtmlFiles) and sets `files`.", &[
            ("text", Value::from("Choose file\u{2026}")), ("focusable", Value::Bool(true)), ("role", Value::from("button")), ("on-click", Value::from(crate::html_forms::FILE)),
        ], vec![
            text("accept").with_doc("The file types to offer: '.png,.jpg' or 'image/*'."),
            flag("multiple").with_doc("More than one file can be chosen."),
            text("files").with_doc("The chosen paths, one per line (set by the app)."),
            text("on-change").with_doc("Action name sent (event 'change') when files were chosen; the payload is the paths, one per line."),
        ]);
        add(self, "hidden-input", "box", "HTML preset: <input type=\"hidden\">. Not shown; its name and value are part of the form's data.", &[("display", Value::from("none"))], vec![]);
        // what a browser does not show, or shows only with scripts off
        let none = || ("display", Value::from("none"));
        add(self, "noscript", "box", "HTML preset: content for a browser with scripts turned off. Not shown, as in a browser that runs scripts.", &[none()], vec![]);
        add(self, "template", "box", "HTML preset: markup that is not part of the page. Not shown.", &[none()], vec![]);
        add(self, "base", "box", "HTML preset: the base URL of a page. Not shown and left out: paths are from the asset root.", &[none()], vec![text("href"), text("target")]);
        add(self, "colgroup", "box", "HTML preset: a group of table columns. Not shown (a table is a grid).", &[none()], vec![text("span")]);
        add(self, "col", "box", "HTML preset: a table column. Not shown (a table is a grid).", &[none()], vec![text("span")]);
        add(self, "track", "box", "HTML preset: subtitles of a video. Not shown.", &[none()], vec![text("kind"), text("src"), text("srclang"), flag("default")]);
        add(self, "area", "box", "HTML preset: a region of an image map. Not shown: image maps are not supported.", &[none()], vec![text("alt"), text("coords"), text("shape"), text("href"), text("target")]);
        add(self, "optgroup", "box", "HTML preset: a group of options in a select. Its options are the select's options.", &[none()], vec![flag("disabled")]);
        add(self, "slot", "box", "HTML preset: a slot of a web component. No box (display: contents): its children show in its place.", &[("display", Value::from("contents"))], vec![]);
        // other documents and plug-ins: an empty box, with a warning (html_built)
        let inline_block = || ("display", Value::from("inline-block"));
        add(self, "iframe", "box", "HTML preset: another document in the page. Not supported: an empty box (300 x 150, a 2px inset border), with a warning.", &[inline_block()], vec![
            text("src"), text("srcdoc"), text("allow"), flag("allowfullscreen"), text("sandbox"),
        ]);
        add(self, "embed", "box", "HTML preset: content for a plug-in. Not supported: an empty box, with a warning.", &[inline_block()], vec![text("src")]);
        add(self, "object", "span", "HTML preset: an external resource. Not loaded: its fallback content shows (as in a browser that cannot show the resource), with a warning.", &[], vec![text("data")]);
        for name in FREE {
            self.ctx.allow_free_attribute(name);
        }
        // what is left out, and what to write instead
        for tag in ["frame", "frameset"] {
            self.explain_missing_element(tag, "embedded documents are not supported; load the other document as a sandboxed document into a box (Ui::load_document; guide page 'Assets', 'Loading remote UI safely')");
        }
        for (tag, use_) in [("font", "a span with color, font-family and font-size"), ("center", "text-align: center, or a flex box with justify-content: center"), ("big", "a span with font-size: larger"), ("tt", "<code>"), ("strike", "<s>"), ("marquee", "a CSS animation"), ("blink", "a CSS animation")] {
            self.explain_missing_element(tag, &format!("old HTML is not supported; use {use_}"));
        }    }

    /// The type an HTML element is made as, when it is not its tag: an
    /// `input` by its `type`, `meter`, `select` and the like. Widgets of
    /// rf-widgets where they fit; without them the controls that need one
    /// are errors that say so, and date and time fields are text fields.
    /// Such a node keeps its HTML name as its alias (`Node::alias`, set
    /// in markup.rs): the page's `input` rules match it, as in a browser.
    pub(crate) fn html_type(&self, tag: &str, attrs: &[Attr]) -> Result<Option<&'static str>, String> {
        // (a placeholder of a page without the widgets is not the widget)
        let placeholders = self.html.as_ref().map(|h| &h.placeholders);
        let have = |ty: &str| self.ctx.registry().find(self.ctx.intern(ty)).is_some_and(|t| !placeholders.is_some_and(|p| p.contains(&t)));
        let widget = |what: &str, ty: &'static str| match have(ty) {
            true => Ok(Some(ty)),
            false => Err(format!("{what} is the '{ty}' widget of rf-widgets: install the widgets before the markup is loaded (Widgets::install(&mut ui, &WidgetsInfo::default()) in Rust, rfEnableWidgets in C)")),
        };
        let attr = |name: &str| attrs.iter().find(|a| a.name == name).map(|a| &a.value);
        match tag {
            "input" => {
                let t = match attr("type") {
                    Some(AttrValue::String(t)) => t.to_ascii_lowercase(),
                    _ => String::new(),
                };
                match t.as_str() {
                    "checkbox" => widget("<input type=\"checkbox\">", "checkbox"),
                    "radio" => widget("<input type=\"radio\">", "radio"),
                    "range" => widget("<input type=\"range\">", "slider"),
                    "number" if have("number-field") => Ok(Some("number-field")),
                    "date" if have("date-picker") => Ok(Some("date-picker")),
                    "time" if have("time-picker") => Ok(Some("time-picker")),
                    "color" if have("color-picker") => Ok(Some("color-picker")),
                    "file" => Ok(Some("file-input")),
                    "hidden" => Ok(Some("hidden-input")),
                    // a text field with suggestions
                    "" | "text" | "search" | "email" | "url" | "tel" if attr("list").is_some() && have("combo-box") => Ok(Some("combo-box")),
                    _ => Ok(None),
                }
            }
            "select" => {
                widget("<select>", "select")?;
                Ok(None)
            }
            // (rf-widgets has a popup menu called `menu`: HTML's is a list)
            "menu" if self.html.as_ref().is_some_and(|h| h.menu.is_none()) => Ok(Some("ul")),
            "option" if !have("option") => Err(format!("<{tag}> needs the widgets of rf-widgets (its options are 'option' nodes): register them before the markup is loaded")),
            "progress" => widget("<progress>", "progress"),
            "meter" => widget("<meter>", "progress"),
            _ => Ok(None),
        }
    }

    /// An attribute HTML writes differently: `Some` when it was handled here.
    /// The `aria-*` attributes are handled in every markup, the others only
    /// with the HTML preset.
    pub(crate) fn html_attr(&mut self, node: NodeId, tag: &str, a: &Attr) -> Option<Result<(), String>> {
        let name = a.name.as_str();
        let html = self.html_preset();
        if !html && !name.starts_with("aria-") {
            return None;
        }
        // (the option's select takes it when its children are made: `html_built`)
        if html && (tag, name) == ("option", "selected") {
            return Some(Ok(()));
        }
        let set = |ui: &mut Ui, prop: &str, v: Value| Some(ui.ctx.set(node, prop, v).map_err(|e| e.to_string()));
        let has = |ui: &Ui, prop: &str| ui.ctx.type_info(node).is_some_and(|t| t.property(ui.ctx.intern(prop)).is_some());
        // ARIA: kept as written (for `[aria-expanded=true]` rules), and
        // what the engine knows of it goes to its own properties
        if let Some(aria) = name.strip_prefix("aria-") {
            let v = match &a.value {
                AttrValue::String(s) => s.clone(),
                AttrValue::Flag => "true".into(),
                AttrValue::Binding(_) => return None,
            };
            if let Err(e) = self.ctx.set(node, name, v.as_str()) {
                return Some(Err(e.to_string()));
            }
            let truth = || Value::Bool(v == "true");
            let _ = match aria {
                "label" => self.ctx.set(node, atoms::LABEL, v.as_str()),
                "labelledby" => self.ctx.set(node, atoms::LABELLED_BY, v.split_whitespace().next().unwrap_or("")),
                "describedby" => self.ctx.set(node, atoms::DESCRIBED_BY, v.split_whitespace().next().unwrap_or("")),
                "controls" => self.ctx.set(node, atoms::CONTROLS, v.as_str()),
                "activedescendant" => self.ctx.set(node, atoms::ACTIVE_DESCENDANT, v.as_str()),
                "expanded" => self.ctx.set(node, atoms::EXPANDED, if v == "true" { "true" } else { "false" }),
                "selected" => self.ctx.set(node, atoms::SELECTED, truth()),
                "checked" if v != "mixed" => self.ctx.set(node, atoms::CHECKED, truth()),
                "level" => self.ctx.set(node, atoms::LEVEL, v.as_str()),
                "setsize" => self.ctx.set(node, atoms::SET_SIZE, v.as_str()),
                "posinset" => self.ctx.set(node, atoms::POS_IN_SET, v.as_str()),
                // (`aria-modal` stays as written: the style pass makes the
                // node a focus scope that does not hold the pointer, see
                // `NodeLayout::aria_modal`)
                // a live region is a status (polite) or an alert (assertive)
                "live" if v == "polite" || v == "assertive" => match self.ctx.get_set(node, atoms::ROLE) {
                    None => self.ctx.set(node, atoms::ROLE, if v == "polite" { "status" } else { "alert" }),
                    Some(_) => Ok(()),
                },
                // (aria-hidden and aria-disabled are read where they count, access.rs)
                _ => Ok(()),
            };
            return Some(Ok(()));
        }
        if !html {
            return None;
        }
        // an input that is a widget (see `html_type`), not a text field
        let widget = tag == "input" && !self.is_type(node, atoms::INPUT);
        let v = match &a.value {
            AttrValue::String(s) => s.clone(),
            AttrValue::Flag => String::new(),
            AttrValue::Binding(_) => return self.html_bound_attr(node, tag, a, widget),
        };
        let flag = matches!(a.value, AttrValue::Flag);
        match (tag, name) {
            // (made as its widget by `html_type`; kept as written, for
            // `input[type=date]` rules and the keyboard on the screen)
            ("input", "type") if widget => Some(self.ctx.set(node, "type", v.as_str()).map_err(|e| e.to_string())),
            // (kept as written too, for `input[type=search]` rules)
            ("input", "type") => match self.ctx.set(node, "type", v.as_str()) {
                Ok(()) => Some(self.html_text_type(node, &v, true)),
                Err(e) => Some(Err(e.to_string())),
            },
            // a text field's value is its text (a widget's `value` is its
            // own; a checkbox keeps it as text, for the form's data)
            ("input" | "textarea", "value") if !widget => set(self, "text", Value::from(v)),
            // (`text` of a date, time, color, number or range input is its value)
            ("input", "text") if widget && has(self, "value") => set(self, "value", Value::from(v)),
            ("input", "list") => {
                if widget {
                    // the options come from the datalist when the page is built
                    if let Some(h) = self.html.as_mut() {
                        h.lists.push((node, v.clone()));
                    }
                } else {
                    self.frame.warn("<input list> shows no suggestions without rf-widgets: register the widgets, then it is a combo-box".into());
                }
                set(self, "list", Value::from(v))
            }
            ("input" | "textarea", "maxlength" | "minlength") if widget => Some(Ok(())),
            ("input" | "textarea", "maxlength") => set(self, "max-length", Value::from(v)),
            ("input" | "textarea", "minlength") => set(self, "min-length", Value::from(v)),
            ("input" | "textarea", "readonly") if !self.is_type(node, atoms::INPUT) => {
                self.frame.warn(format!("readonly on a widget (<{tag}>) is not supported; use disabled"));
                Some(Ok(()))
            }
            // a meter is a progress bar from min to max
            ("meter", "min" | "low" | "high" | "optimum") => {
                if name == "min" {
                    // (value and max are made relative to min in `html_built`)
                    if let Some(h) = self.html.as_mut() {
                        h.meter_min.push((node, v.trim().parse().unwrap_or(0.0)));
                    }
                }
                Some(Ok(()))
            }
            ("select", "multiple") => {
                self.frame.warn("<select multiple> chooses one option here: the select widget of rf-widgets holds one value; use checkboxes or a list".into());
                Some(Ok(()))
            }
            // the HTML5 drag events: the source's go to on-drag (drag-start,
            // drag, drag-end), the target's to on-drop (drop-enter,
            // drop-leave, drop); there is no separate dragover
            (_, "ondragstart" | "ondrag" | "ondragend") => set(self, "on-drag", Value::from(v)),
            (_, "ondragenter" | "ondragover" | "ondragleave" | "ondrop") => set(self, "on-drop", Value::from(v)),
            (_, "tabindex") => {
                let n: i64 = v.trim().parse().unwrap_or(0);
                if n > 0 {
                    self.frame.warn(format!("tabindex=\"{n}\": a positive tabindex is taken as 0; Tab goes in the order of the tree (move the element instead)"));
                }
                // (kept as written: a scope opens on the panel with -1, see `scope_focus`)
                let _ = self.ctx.set(node, "tabindex", v);
                set(self, "focusable", Value::Bool(n >= 0))
            }
            (_, "autofocus") => {
                if self.document_being_built().is_some() {
                    // a sandboxed document cannot take the keyboard: what
                    // the user types next would go into the document
                    self.frame.warn("autofocus: left out in a document that is not trusted (the user gives it the focus)".to_string());
                    return Some(Ok(()));
                }
                let _ = self.ctx.set(node, "autofocus", "true");
                if let Some(h) = self.html.as_mut() {
                    h.autofocus = Some(node);
                }
                Some(Ok(()))
            }
            (_, "role") => match map_role(v.trim()) {
                Some(r) => set(self, "role", Value::from(r)),
                None => {
                    self.frame.warn(format!("role=\"{v}\" is not a role the engine knows; the role comes from the element (see the 'role' property for the list)"));
                    Some(Ok(()))
                }
            },
            // a tooltip (rf-widgets shows `title` like `tooltip`)
            (_, "title") if !has(self, "title") => {
                let r = self.ctx.set(node, "title", v.as_str());
                if self.ctx.registry().find(self.ctx.intern("tooltip")).is_some() && self.ctx.get_set(node, atoms::ON_HOVER).is_none() {
                    let _ = self.ctx.set(node, atoms::ON_HOVER, TIP);
                }
                Some(r.map_err(|e| e.to_string()))
            }
            (_, "hidden") if !has(self, "hidden") => Some(self.ctx.set(node, "hidden", if flag { "" } else { v.as_str() }).map_err(|e| e.to_string())),
            _ => None,
        }
    }

    /// A bound attribute (`maxlength={n}`, `value={bind name}`) that HTML
    /// names another way: it is bound to the same property as the
    /// attribute written as text (see `html_attr`). None: bound as named.
    fn html_bound_attr(&mut self, node: NodeId, tag: &str, a: &Attr, widget: bool) -> Option<Result<(), String>> {
        let has = |ui: &Ui, prop: &str| ui.ctx.type_info(node).is_some_and(|t| t.property(ui.ctx.intern(prop)).is_some());
        let prop = match (tag, a.name.as_str()) {
            // (a widget has no text limits, as when written as text)
            ("input", "maxlength" | "minlength") if widget => return Some(Ok(())),
            ("input" | "textarea", "maxlength") => "max-length",
            ("input" | "textarea", "minlength") => "min-length",
            ("input" | "textarea", "value") if !widget => "text",
            // a date, time, color, number or range input: its widget's
            // value (React writes `value={day}`; `text={bind day}` works too)
            ("input", "text" | "value") if widget && has(self, "value") => "value",
            _ => return None,
        };
        let renamed = Attr { name: prop.to_string(), ..a.clone() };
        let r = self.apply_attr(node, &renamed).map_err(|e| e.to_string());
        if widget {
            self.web_value(node);
        }
        Some(r)
    }

    /// A signal bound both ways to the value of an input that is a widget
    /// holds the value as the web writes it: a color as `#rrggbb` text,
    /// not a color (the widget's value). Then a two-way binding keeps it
    /// text (see `Ui::sync_two_way`).
    fn web_value(&mut self, node: NodeId) {
        let value = self.ctx.intern("value");
        let Some(s) = self.signals.two_way_signal(node, value) else { return };
        if let v @ Value::Color(_) = self.signals.value(s) {
            let text = crate::expr::text(v);
            self.signals.write(s, Value::from(text));
        }
    }

    /// The `type` of an `<input>` that is a text field: `password` shows
    /// dots, the other text types do not. At load (`first`) the type's
    /// pattern is set by `html_built`; a later change sets it here.
    fn html_text_type(&mut self, node: NodeId, v: &str, first: bool) -> Result<(), String> {
        let t = v.trim().to_ascii_lowercase();
        let t = if t.is_empty() { "text" } else { t.as_str() };
        if let Some(pattern) = text_type(t) {
            if !first || t == "password" {
                self.ctx.set(node, atoms::PASSWORD, t == "password").map_err(|e| e.to_string())?;
            }
            if !first {
                // the pattern of the type, unless the page wrote its own
                let now = self.ctx.get_set(node, atoms::PATTERN).and_then(Value::as_str).unwrap_or("");
                let ours = now.is_empty() || is_type_pattern(now);
                if ours {
                    let _ = self.ctx.set(node, atoms::PATTERN, pattern);
                }
            }
            if first && matches!(t, "date" | "time" | "color" | "month" | "week" | "datetime-local") {
                let with = match t {
                    "date" => "the date-picker widget of rf-widgets (its feature 'pickers')",
                    "time" => "the time-picker widget of rf-widgets (its feature 'pickers')",
                    "color" => "the color-picker widget of rf-widgets (its feature 'pickers')",
                    _ => "a date-picker and a time-picker of rf-widgets side by side",
                };
                self.frame.warn(format!("<input type=\"{t}\"> is a text field here (a value that is not in the ISO form makes it :invalid); for a picker use {with}"));
            }
            return Ok(());
        }
        match t {
            "submit" | "reset" | "button" | "image" => Err(format!("<input type=\"{t}\"> is not in the HTML preset; write <button type=\"{t}\">...</button> instead")),
            "checkbox" | "radio" | "range" | "file" | "hidden" if !first => Err(format!("<input type=\"{t}\">: the type changed after the page was built, and a text field cannot become a {t} widget; it stays a text field as it was (write the type as text, or switch between two inputs with <show>)")),
            // (a page without the widgets: a text field, and the load said so)
            "checkbox" | "radio" | "range" => Ok(()),
            other => Err(format!("<input type=\"{other}\"> is not an input type; use text, password, email, url, tel, search, number, date, time, color, file, hidden, checkbox, radio or range")),
        }
    }

    /// The `type` of a node changed after load (a binding such as
    /// `type={shown ? "text" : "password"}`, or `Ui::set`): an `<input>`
    /// that is a text field follows it. A type it cannot take (a text
    /// field that should become a checkbox) is a warning, and the field
    /// stays as it was (a password field keeps its dots).
    pub(crate) fn html_input_type_changed(&mut self, node: NodeId) {
        if !self.is_type(node, atoms::INPUT) {
            return;
        }
        let Some(h) = self.html.as_deref() else { return };
        let v = match self.ctx.get_set(node, h.type_attr) {
            Some(Value::String(s)) => s.to_string(),
            Some(Value::Null) | None => String::new(),
            Some(v) => crate::expr::text(v),
        };
        if let Err(why) = self.html_text_type(node, &v, false) {
            self.frame.warn(why);
        }
    }

    /// After an HTML element and its children were made: what needs both
    /// (a select's chosen option, a picture's source, a meter's range, an
    /// inline svg's picture, a video's poster).
    pub(crate) fn html_built(&mut self, doc: &Arc<Document>, i: usize, node: NodeId) {
        let NodeKind::Element { tag, attrs } = &doc.nodes[i].kind else { return };
        let attr = |name: &str| attrs.iter().find(|a| a.name == name).and_then(|a| match &a.value {
            AttrValue::String(s) => Some(s.as_str()),
            AttrValue::Flag => Some(""),
            AttrValue::Binding(_) => None,
        });
        match tag.as_str() {
            "select" => self.html_select(doc, i, node),
            "picture" => self.html_picture(node),
            // a progress bar without a value: the progress is not known
            "progress" if attr("value").is_none() => {
                let _ = self.ctx.set(node, "indeterminate", true);
            }
            "meter" => {
                let min = self.html.as_mut().and_then(|h| h.meter_min.iter().position(|m| m.0 == node).map(|k| h.meter_min.swap_remove(k).1)).unwrap_or(0.0);
                let num = |s: Option<&str>, d: f64| s.and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(d);
                let (value, max) = (num(attr("value"), 0.0), num(attr("max"), 1.0));
                let range = (max - min).max(0.0);
                let _ = self.ctx.set(node, "max", range);
                let _ = self.ctx.set(node, "value", (value - min).clamp(0.0, range));
                // low, high and optimum, from min as well (HTML's defaults:
                // min, max and the middle); the widget colours the fill by
                // the region the value is in
                let low = (num(attr("low"), min) - min).clamp(0.0, range);
                let high = (num(attr("high"), max) - min).clamp(low, range);
                let optimum = (num(attr("optimum"), (min + max) / 2.0) - min).clamp(0.0, range);
                for (p, v) in [("low", low), ("high", high), ("optimum", optimum)] {
                    let _ = self.ctx.set(node, p, v);
                }
            }
            // a number input shows its value as written (`5`, not `5.000`;
            // `2.50`, not `2.5`)
            // and steps by 1, as in a browser, unless the page gives a step
            "input" if self.is_type(node, self.ctx.intern("number-field")) => {
                let _ = self.ctx.set(node, "precision", Value::Int(-1));
                // the value shows as written (`2.50`, not `2.5`), and the
                // form sends it so
                if let Some(v) = attr("value").map(str::trim).filter(|v| !v.is_empty()) {
                    let _ = self.ctx.set(node, "written", v);
                }
                if attr("step").is_none_or(|s| s.trim().parse::<f64>().is_err()) && attrs.iter().all(|a| a.name != "step" || !matches!(a.value, AttrValue::Binding(_))) {
                    let _ = self.ctx.set(node, "step", 1.0);
                }
            }
            "input" if self.is_type(node, atoms::INPUT) => {
                // the pattern of the type (email, url ...) when none is written
                let t = attr("type").unwrap_or("text").to_ascii_lowercase();
                if attr("pattern").is_none()
                    && let Some(p) = text_type(&t).filter(|p| !p.is_empty())
                {
                    let _ = self.ctx.set(node, "pattern", p);
                }
            }
            // HTML's default size of a textarea: 20 characters by 2 lines
            "textarea" => {
                for (p, n) in [(atoms::ROWS, 2), (atoms::COLS, 20)] {
                    if self.ctx.get_set(node, p).is_none() {
                        let _ = self.ctx.set(node, p, Value::Int(n));
                    }
                }
            }
            "iframe" | "embed" => self.frame.warn(format!("<{tag}> is an empty box: renderfi shows no other documents or plug-ins. Load another document as a sandboxed document into a box (Ui::load_document; guide page 'Assets', 'Loading remote UI safely')")),
            "object" => self.frame.warn("<object> is not loaded: its fallback content shows. Use an img or an svg for a picture".into()),
            "map" => self.frame.warn("<map> does nothing: image maps are not supported; put links (a) over the image".into()),
            "video" | "audio" => {
                // (a player, rf-video's `video`: it plays, and it hides
                // the poster when its first picture shows)
                let player = self.is_native_type(node);
                if !player {
                    let what = if tag == "video" { "<video> is a placeholder: it shows the poster. To play video, install rf-video before the HTML preset is turned on (rf_video::install; guide page 'Video')" } else { "<audio> is not played yet: play sound from the app with rf-audio" };
                    self.frame.warn(what.into());
                }
                // The poster is an `img` child. A placeholder has one when
                // it has the attribute; a poster that is a binding
                // (`poster={item.poster}`) is the same binding on the
                // image. A video has always one: the player gives it the
                // `poster` of the video whenever that changes (a binding,
                // or the app sets it later).
                let bound = if tag == "video" { attrs.iter().find(|a| a.name == "poster" && matches!(a.value, AttrValue::Binding(_))) } else { None };
                let poster = attr("poster").filter(|p| !p.is_empty());
                if (poster.is_some() || bound.is_some() || (player && tag == "video"))
                    && let Ok(img) = self.ctx.create("img")
                {
                    // (the poster is placed like the pictures of the video:
                    // `contain` unless the video says otherwise)
                    let _ = self.set_style(img, "width: 100%; height: 100%; object-fit: inherit; object-position: inherit");
                    let _ = self.ctx.append_child(node, img);
                    if let Some(poster) = poster {
                        let _ = self.ctx.set(img, atoms::SRC, poster);
                    } else if let (Some(a), false) = (bound, player)
                        && let Err(e) = self.apply_attr(img, &Attr { name: "src".into(), ..a.clone() })
                    {
                        self.frame.warn(format!("<video poster>: {e}"));
                    }
                }
            }
            _ => {}
        }
    }

    /// An `svg` element written with SVG markup inside (`<svg viewBox=..>
    /// <path d=../></svg>`, with or without the HTML preset): the markup
    /// is its picture, registered as a vector image. The children are not
    /// made as nodes.
    pub(crate) fn inline_svg(&mut self, doc: &Arc<Document>, i: usize, node: NodeId, errors: &mut Vec<Diagnostic>) {
        let (source, live) = svg_source(doc, i);
        if !live.is_empty() {
            self.live_shape_values(node, live, errors);
        }
        if self.document_being_built().is_some() {
            // a sandboxed document: the picture counts for its limits
            match self.document_svg(&source) {
                Ok(name) => {
                    let _ = self.ctx.set(node, atoms::SRC, name.as_str());
                }
                Err(e) => errors.push(Diagnostic { pos: doc.nodes[i].pos, message: format!("<svg>: {e}") }),
            }
            return;
        }
        // The name is made from the source: the same icon in every row of
        // a list is one picture, parsed once. And the pictures do not pile
        // up when rows are made and destroyed: there is one per source.
        let name = format!("inline-svg:{:x}", source_key(&source));
        let added = match self.vectors.named(&name) {
            Some(_) => Ok(()),
            None => self.add_svg(&name, &source),
        };
        match added {
            Ok(()) => {
                let _ = self.ctx.set(node, atoms::SRC, name.as_str());
            }
            Err(e) => errors.push(Diagnostic { pos: doc.nodes[i].pos, message: format!("<svg>: the SVG inside does not parse: {e:?}") }),
        }
    }

    /// The values of the shapes of an inline svg that change: a bound
    /// attribute (`stroke-dashoffset={ring.off}`) and a declaration with
    /// `var()` in a `style` attribute (`style="stroke-dasharray:
    /// var(--dash)"`). They are not in the picture's source: the node
    /// keeps them in its free attribute `svg-shape-css` (one line each:
    /// element number, property, value), and styling puts them in the
    /// node's SVG paint values with the node's variables filled in
    /// (frame.rs), as the page's shape rules are (svg_shapes.rs). So a
    /// new value of the data or of a variable makes the picture again. A
    /// bound attribute goes through a custom property of the node,
    /// `--rf-shape-<element>-<property>`, bound like any other.
    fn live_shape_values(&mut self, node: NodeId, live: Vec<LiveValue>, errors: &mut Vec<Diagnostic>) {
        const ATTR: &str = "svg-shape-css";
        self.ctx.allow_free_attribute(ATTR);
        let mut lines = String::new();
        for v in live {
            let value = match v.value {
                Live::Css(css) => css,
                Live::Text(text, pos) => {
                    let var = format!("--rf-shape-{}-{}", v.element, v.name.trim_start_matches('#'));
                    if let Err(e) = self.bind_text_var(node, &var, &text) {
                        errors.push(Diagnostic { pos, message: format!("<svg>: {}: {e}", rf_markup::plain_text(&text)) });
                        continue;
                    }
                    format!("var({var})")
                }
                // (a bound attribute of the svg itself that the node takes,
                // `class`, `on-click`, `aria-label`, is bound on the node; the
                // picture's, `viewBox`, `preserveAspectRatio`, go on)
                Live::Bound(ref expr, pos) if v.element == 0 && !self.is_svg_own_attr(node, &Attr { name: v.name.clone(), value: AttrValue::Binding(expr.clone()), pos }) => continue,
                Live::Bound(expr, pos) => {
                    let var = format!("--rf-shape-{}-{}", v.element, v.name);
                    let a = Attr { name: var.clone(), value: AttrValue::Binding(expr), pos };
                    if let Err(e) = self.apply_attr(node, &a) {
                        errors.push(Diagnostic { pos, message: format!("<svg>: {}={{..}}: {e}", v.name) });
                        continue;
                    }
                    format!("var({var})")
                }
            };
            lines.push_str(&format!("{}\t{}\t{}\n", v.element, v.name, value));
        }
        if !lines.is_empty() {
            let _ = self.ctx.set(node, ATTR, lines.as_str());
        }
    }

    /// The `width` or `height` attribute of an `<svg>` (inline or with
    /// `src`) or an HTML `<img>`: a size that the page's CSS wins over, as
    /// on the web (a presentation hint). It is kept as `width-hint` or
    /// `height-hint`, and a sheet of the engine, first in the cascade and
    /// with no specificity, reads it:
    /// `:where([width-hint]) { width: attr(width-hint type(<length-percentage>)) }`.
    /// With one side only, the other is `auto`: the picture keeps its aspect.
    /// With both as numbers, they are also its aspect ratio (HTML maps them
    /// to `aspect-ratio: auto w / h`): a picture that is not loaded yet
    /// (or never) has that ratio (see `FrameState::measure`; once it loads,
    /// its own ratio wins), and a video or a canvas has it as `aspect-ratio`.
    /// A canvas's attributes are its natural size only, not a CSS size
    /// (HTML maps them to no CSS property): its `width: auto` is that
    /// size, or the width its CSS height and ratio give.
    pub(crate) fn size_hint(&mut self, node: NodeId, name: &str, value: &str) {
        const SHEET: &str = "size-hints";
        if !self.sheets.iter().any(|(n, _)| n == SHEET) {
            self.ctx.allow_free_attribute("width-hint");
            self.ctx.allow_free_attribute("height-hint");
            self.ctx.allow_free_attribute("ratio-hint");
            let css = ":where([width-hint]:not(canvas)) { width: attr(width-hint type(<length-percentage>)) } :where([height-hint]:not(canvas)) { height: attr(height-hint type(<length-percentage>)) } :where([ratio-hint]) { aspect-ratio: attr(ratio-hint type(<number>)) }";
            if let Ok(sheet) = rf_markup::parse_stylesheet(css) {
                self.put_first_stylesheet(SHEET, std::sync::Arc::new(sheet));
            }
        }
        // (a number is px; `100%` and the units go as they are)
        let _ = self.ctx.set(node, if name == "width" { "width-hint" } else { "height-hint" }, value.trim());
        // (a video or a canvas has no picture of its own: its ratio is a CSS one)
        let boxed = ["video", "canvas"].iter().any(|t| self.ctx.lookup_atom(t).is_some_and(|v| self.is_type(node, v)));
        if boxed && let Some((w, h)) = crate::frame::ratio_hints(&self.ctx, node) {
            let _ = self.ctx.set(node, "ratio-hint", (w / h).to_string());
        }
    }

    /// A presentation attribute of an `<svg>` (`color="#777"`,
    /// `color="rgb(var(--ink))"`, one of [`SVG_HINTS`]): a hint that every
    /// rule of the page's CSS wins over, as on the web (it counts as a rule
    /// of specificity 0 before every sheet). The value goes to the custom property `--svg-hint-<name>`
    /// of the node, and a sheet of the engine, first in the cascade and
    /// with no specificity, reads it: `:where(svg[svg-hint-color]) {
    /// color: var(--svg-hint-color) }`. So `var()` is worked out for the
    /// node, like any other.
    pub(crate) fn svg_hint(&mut self, node: NodeId, name: &str, value: &str) {
        const SHEET: &str = "svg-hints";
        if !self.sheets.iter().any(|(n, _)| n == SHEET) {
            let mut css = String::new();
            for p in SVG_HINTS {
                self.ctx.allow_free_attribute(&format!("svg-hint-{p}"));
                css.push_str(&format!(":where(svg[svg-hint-{p}]) {{ {p}: var(--svg-hint-{p}) }} "));
            }
            if let Ok(sheet) = rf_markup::parse_stylesheet(&css) {
                self.put_first_stylesheet(SHEET, std::sync::Arc::new(sheet));
            }
        }
        let _ = self.ctx.set(node, format!("svg-hint-{name}").as_str(), "1");
        // (empty: the value is bound to data, see `build_element_inner`)
        if !value.trim().is_empty() {
            let _ = self.set_css_var(node, &format!("--svg-hint-{name}"), Some(value.trim()));
        }
    }

    /// An attribute of an inline `<svg>` that the node does not take
    /// (`viewBox`, `fill`, `xmlns` ...): it is part of the picture.
    pub(crate) fn is_svg_own_attr(&self, node: NodeId, a: &Attr) -> bool {
        // (the SVG paint attributes, `fill`, `stroke` ..., are the
        // picture's: as properties of the node they would be CSS that wins)
        if rf_core::svg_paint::SvgPaint::bit(&a.name) != 0 {
            return true;
        }
        // (the `style` attribute is the node's own CSS, and custom
        // properties are the node's: the shapes read them with var())
        if a.name == "style" || a.name.starts_with("--") {
            return false;
        }
        let name = self.ctx.intern(&a.name);
        self.ctx.type_info(node).is_some_and(|t| t.property(name).is_none()) && !self.ctx.is_free_attribute(name)
    }

    /// After the options of a `select` were made: the select's value is
    /// that of its first option with `selected`; with none (and no `value`
    /// on the select), that of its first option that is not disabled, as
    /// on the web.
    fn html_select(&mut self, doc: &Arc<Document>, i: usize, select: NodeId) {
        let attr = |c: usize, name: &str| match &doc.nodes[c].kind {
            NodeKind::Element { tag, attrs } if tag == "option" => attrs.iter().find(|a| a.name == name).map(|a| a.value.clone()),
            _ => None,
        };
        let is_option = |c: usize| matches!(&doc.nodes[c].kind, NodeKind::Element { tag, .. } if tag == "option");
        let has_value = matches!(&doc.nodes[i].kind, NodeKind::Element { attrs, .. } if attrs.iter().any(|a| a.name == "value" || a.name == "placeholder"));
        // (the options of an optgroup are the select's options too)
        let group = |c: usize| matches!(&doc.nodes[c].kind, NodeKind::Element { tag, .. } if tag == "optgroup");
        let kids: Vec<usize> = doc.nodes[i].children.iter().flat_map(|&c| if group(c) { doc.nodes[c].children.clone() } else { vec![c] }).collect();
        let chosen = kids.iter().copied().find(|&c| attr(c, "selected").is_some());
        let chosen = chosen.or_else(|| kids.iter().copied().find(|&c| !has_value && is_option(c) && attr(c, "disabled").is_none()));
        let Some(c) = chosen else { return };
        let value = match attr(c, "value") {
            Some(AttrValue::String(v)) => v,
            _ => doc.nodes[c].children.iter().filter_map(|&t| match &doc.nodes[t].kind {
                NodeKind::Text(t) => Some(t.trim()),
                _ => None,
            }).collect::<Vec<_>>().join(" "),
        };
        let _ = self.ctx.set(select, "value", value);
    }

    /// A picture's img gets the first URL of the first source whose type
    /// the decoders read (any source without a type counts), else keeps its own.
    fn html_picture(&mut self, picture: NodeId) {
        let kids = self.ctx.node(picture).map(|n| n.children.clone()).unwrap_or_default();
        let source = self.ctx.registry().find(self.ctx.intern("source"));
        let text = |ui: &Ui, n: NodeId, p: &str| ui.ctx.get_set(n, ui.ctx.intern(p)).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let Some(img) = kids.iter().copied().find(|&k| self.is_type(k, atoms::IMAGE)) else { return };
        for &s in kids.iter().filter(|&&k| self.ctx.node(k).map(|n| n.ty) == source) {
            let ty = text(self, s, "type");
            if !ty.is_empty() && !IMAGE_TYPES.contains(&ty.to_ascii_lowercase().as_str()) {
                continue;
            }
            let set = text(self, s, "srcset");
            let url = set.split(',').next().and_then(|c| c.split_whitespace().next()).map(str::to_string).filter(|u| !u.is_empty()).unwrap_or_else(|| text(self, s, "src"));
            if !url.is_empty() {
                let _ = self.ctx.set(img, atoms::SRC, url.as_str());
                return;
            }
        }
    }

    /// After a page was built: the combo-boxes of `<input list>` get the
    /// options of their datalist.
    pub(crate) fn html_page_built(&mut self) {
        let Some(lists) = self.html.as_mut().map(|h| std::mem::take(&mut h.lists)) else { return };
        for (combo, id) in lists {
            let Some(list) = self.ctx.find_by_id(&id) else {
                self.frame.warn(format!("<input list=\"{id}\">: there is no <datalist id=\"{id}\">"));
                continue;
            };
            let options = self.ctx.node(list).map(|n| n.children.clone()).unwrap_or_default();
            for o in options {
                let Ok(copy) = self.ctx.create("option") else { continue };
                for p in [atoms::TEXT, self.ctx.intern("value")] {
                    if let Some(v) = self.ctx.get_set(o, p).cloned() {
                        let _ = self.ctx.set(copy, p, v);
                    }
                }
                // (an option written with a value only shows the value)
                if self.ctx.get_set(copy, atoms::TEXT).is_none()
                    && let Some(v) = self.ctx.get_set(o, self.ctx.intern("value")).cloned()
                {
                    let _ = self.ctx.set(copy, atoms::TEXT, v);
                }
                let _ = self.ctx.append_child(combo, copy);
            }
        }
    }
}

/// The SVG text of the inline `<svg>` element `i`, written back from the
/// markup (with the SVG namespace when it has none).
/// The SVG names with capitals (the markup reads names in lowercase):
/// the lists of the HTML parser ("adjust SVG attributes" and the tag names).
const SVG_TAGS: &[&str] = &[
    "altGlyph", "altGlyphDef", "altGlyphItem", "animateColor", "animateMotion", "animateTransform", "clipPath", "feBlend", "feColorMatrix", "feComponentTransfer", "feComposite", "feConvolveMatrix", "feDiffuseLighting", "feDisplacementMap", "feDistantLight", "feDropShadow", "feFlood", "feFuncA", "feFuncB", "feFuncG", "feFuncR", "feGaussianBlur", "feImage", "feMerge", "feMergeNode", "feMorphology", "feOffset", "fePointLight", "feSpecularLighting", "feSpotLight", "feTile", "feTurbulence", "foreignObject", "glyphRef", "linearGradient", "radialGradient", "textPath",
];
const SVG_ATTRS: &[&str] = &[
    "attributeName", "attributeType", "baseFrequency", "baseProfile", "calcMode", "clipPathUnits", "diffuseConstant", "edgeMode", "filterUnits", "glyphRef", "gradientTransform", "gradientUnits", "kernelMatrix", "kernelUnitLength", "keyPoints", "keySplines", "keyTimes", "lengthAdjust", "limitingConeAngle", "markerHeight", "markerUnits", "markerWidth", "maskContentUnits", "maskUnits", "numOctaves", "pathLength", "patternContentUnits", "patternTransform", "patternUnits", "pointsAtX", "pointsAtY", "pointsAtZ", "preserveAlpha", "preserveAspectRatio", "primitiveUnits", "refX", "refY", "repeatCount", "repeatDur", "requiredExtensions", "requiredFeatures", "specularConstant", "specularExponent", "spreadMethod", "startOffset", "stdDeviation", "stitchTiles", "surfaceScale", "systemLanguage", "tableValues", "targetX", "targetY", "textLength", "viewBox", "viewTarget", "xChannelSelector", "yChannelSelector", "zoomAndPan",
];

/// `name` with the capitals SVG gives it (`viewbox` is `viewBox`).
fn svg_case<'a>(name: &'a str, list: &'static [&'static str]) -> &'a str {
    list.iter().find(|n| n.eq_ignore_ascii_case(name)).copied().unwrap_or(name)
}

/// A number for the source of an inline SVG (FNV-1a, 128 bits: two
/// sources with one number do not happen).
fn source_key(source: &str) -> u128 {
    let mut h: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    for &b in source.as_bytes() {
        h ^= b as u128;
        h = h.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
    }
    h
}

/// A value of a shape of an inline svg that changes (see `live_shape_values`).
pub(crate) struct LiveValue {
    /// The element's number in the picture (`rf_svg::shapes`).
    element: u32,
    /// The SVG property (`stroke-dashoffset`).
    name: String,
    value: Live,
}

enum Live {
    /// A bound attribute: the expression between the braces.
    Bound(String, rf_markup::Pos),
    /// A text with bindings inside an element (`<text>{n}</text>`): the
    /// text as written. Its name is `#text<k>`: the k-th text of the
    /// element that is not only white space.
    Text(String, rf_markup::Pos),
    /// A declaration with `var()`.
    Css(String),
}

/// The SVG text of the inline svg element `i`, and the values of its
/// shapes that change (bound attributes, `var()` in `style`): those are
/// left out of the text.
fn svg_source(doc: &Document, i: usize) -> (String, Vec<LiveValue>) {
    fn esc(s: &str, out: &mut String) {
        for c in s.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '"' => out.push_str("&quot;"),
                c => out.push(c),
            }
        }
    }
    fn write(doc: &Document, i: usize, top: bool, out: &mut String, live: &mut Vec<LiveValue>, count: &mut u32) {
        match &doc.nodes[i].kind {
            NodeKind::Text(t) => esc(t, out),
            NodeKind::Element { tag, attrs } => {
                // (the number of the element, as `rf_svg::shapes` counts)
                let element = *count;
                *count += 1;
                out.push('<');
                out.push_str(svg_case(tag, SVG_TAGS));
                if top && !attrs.iter().any(|a| a.name == "xmlns") {
                    out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
                }
                for a in attrs {
                    // (renderfi's own attributes are not part of the picture)
                    if top && (matches!(a.name.as_str(), "id" | "class" | "style") || a.name.starts_with("on-")) {
                        continue;
                    }
                    let v = match &a.value {
                        AttrValue::String(s) => s.as_str(),
                        AttrValue::Flag => "",
                        AttrValue::Binding(expr) => {
                            // (on the svg itself: those of the picture, `viewBox`, are
                            // picked by `live_shape_values`; the rest are the node's)
                            if !top || !matches!(a.name.as_str(), "width" | "height") {
                                live.push(LiveValue { element, name: svg_case(&a.name, SVG_ATTRS).to_string(), value: Live::Bound(expr.clone(), a.pos) });
                            }
                            continue;
                        }
                    };
                    // (a declaration with var() in a shape's style: a value that changes)
                    let kept;
                    let v = if !top && a.name == "style" && rf_markup::has_var(v) {
                        let mut rest = Vec::new();
                        for d in v.split(';') {
                            match d.split_once(':') {
                                Some((name, value)) if rf_markup::has_var(value) => {
                                    live.push(LiveValue { element, name: name.trim().to_ascii_lowercase(), value: Live::Css(value.trim().to_string()) });
                                }
                                _ => rest.push(d),
                            }
                        }
                        kept = rest.join(";");
                        kept.as_str()
                    } else {
                        v
                    };
                    out.push(' ');
                    out.push_str(svg_case(&a.name, SVG_ATTRS));
                    out.push_str("=\"");
                    esc(v, out);
                    out.push('"');
                }
                out.push('>');
                let mut texts = 0;
                for &c in &doc.nodes[i].children {
                    // (a text with bindings: its value changes; the text as
                    // written keeps its place in the picture)
                    if let NodeKind::Text(t) = &doc.nodes[c].kind
                        && !t.trim().is_empty()
                    {
                        if doc.nodes[c].dynamic && t.contains('{') && !top {
                            live.push(LiveValue { element, name: format!("#text{texts}"), value: Live::Text(t.clone(), doc.nodes[c].pos) });
                        }
                        texts += 1;
                    }
                    write(doc, c, false, out, live, count);
                }
                out.push_str("</");
                out.push_str(svg_case(tag, SVG_TAGS));
                out.push('>');
            }
        }
    }
    let (mut out, mut live, mut count) = (String::new(), Vec::new(), 0);
    write(doc, i, true, &mut out, &mut live, &mut count);
    (out, live)
}
