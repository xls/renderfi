//! The catalog: what the type registry of a UI knows, as text. Every
//! element type with its properties, and every CSS property with its
//! values. It is made once per registry: a registration (a widget library,
//! a plugin, a markup component) makes a new registry, and the next
//! request makes a new catalog.

use renderfi::{Kind, Registry, STYLE_CATEGORIES, Ui, Value};
use std::collections::HashMap;
use std::sync::Arc;

/// What an element type is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// A type of the engine: `box`, `text`, `image`...
    Element,
    /// A type a library or the app registered.
    Widget,
    /// A markup component.
    Component,
    /// A node a widget makes for itself (`slider-thumb`): CSS can style
    /// it, markup does not write it.
    Part,
}

impl Group {
    pub fn name(self) -> &'static str {
        match self {
            Group::Element => "element",
            Group::Widget => "widget",
            Group::Component => "component",
            Group::Part => "part",
        }
    }
}

/// How many values of an enum a doc lists (then "and 20 more").
const VALUES_SHOWN: usize = 12;

/// One property: an attribute of an element type, or a CSS property.
#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub name: String,
    /// `bool`, `int`, `float`, `string`, `color`, `length`, `edges`,
    /// `enum`, or `shorthand` for a CSS shorthand.
    pub kind: &'static str,
    /// The words of an enum (for a shorthand: the words of its parts).
    pub values: Vec<String>,
    pub default: String,
    pub doc: String,
    pub category: String,
    /// The name of an event handler (`on-click`): its value is an action name.
    pub event: bool,
    /// The parts of a shorthand take a color.
    pub color: bool,
    /// The parts of a shorthand take a length.
    pub length: bool,
}

impl Prop {
    /// The text of a hover and of a completion item's doc, Markdown-like:
    /// a short head (the name, the kind, the default), the values of an
    /// enum as a compact list, then the doc.
    ///
    /// ```text
    /// align-items: enum, default `stretch`
    ///
    /// Values: `stretch`, `flex-start`, `center`, `flex-end`, `baseline`
    ///
    /// How the children are placed across the main axis.
    /// ```
    pub fn hover(&self) -> String {
        let mut s = format!("{}: {}", self.name, self.kind);
        if !self.default.is_empty() {
            s.push_str(&format!(", default `{}`", self.default));
        }
        if self.kind == "enum" && !self.values.is_empty() {
            let shown: Vec<String> = self.values.iter().take(VALUES_SHOWN).map(|v| format!("`{v}`")).collect();
            s.push_str("\n\nValues: ");
            s.push_str(&shown.join(", "));
            if self.values.len() > VALUES_SHOWN {
                s.push_str(&format!(" and {} more", self.values.len() - VALUES_SHOWN));
            }
        }
        if !self.doc.is_empty() {
            s.push_str("\n\n");
            s.push_str(&self.doc);
        }
        s
    }

    pub fn takes_color(&self) -> bool {
        self.kind == "color" || self.color
    }

    pub fn takes_length(&self) -> bool {
        matches!(self.kind, "length" | "edges") || self.length
    }
}

/// One element type.
#[derive(Clone, Debug, PartialEq)]
pub struct Type {
    pub name: String,
    /// The type it extends ("" for the root type).
    pub base: String,
    pub doc: String,
    pub group: Group,
    /// Its attributes: its own properties and the ones every element has
    /// (`id`, `class`, the event handlers). The CSS properties, which are
    /// attributes too, are in [`Catalog::css`].
    pub props: Vec<Prop>,
}

impl Type {
    pub fn prop(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }

    pub fn hover(&self) -> String {
        let mut s = format!("<{}>  {}", self.name, self.group.name());
        if !self.base.is_empty() {
            s.push_str(&format!(", a {}", self.base));
        }
        // (a paragraph of its own: the doc is Markdown-like)
        if !self.doc.is_empty() {
            s.push_str("\n\n");
            s.push_str(&self.doc);
        }
        s
    }
}

/// The types and CSS properties of one registry.
pub struct Catalog {
    /// By name.
    pub types: Vec<Type>,
    /// The CSS properties (the style properties of the registry and the
    /// shorthands the CSS parser splits), by name.
    pub css: Vec<Prop>,
    type_index: HashMap<String, usize>,
    css_index: HashMap<String, usize>,
    /// The registry this was made from.
    registry: Arc<Registry>,
}

/// Types that markup does not write as an element of its own.
const NOT_TAGS: [&str; 1] = ["node"];

/// The engine's own element types; every other type is a widget.
const ELEMENTS: [&str; 12] = ["box", "text", "input", "textarea", "image", "svg", "canvas", "splitter", "span", "include", "repeat", "node"];

/// The shorthands the CSS parser knows, with a value that shows their
/// parts and what they are. One whose value the parser does not split in
/// this build is left out.
const SHORTHANDS: [(&str, &str, &str); 30] = [
    ("margin", "1px 2px 3px 4px", "The room outside the border: one to four lengths (top, right, bottom, left)."),
    ("padding", "1px 2px 3px 4px", "The room inside the border: one to four lengths (top, right, bottom, left)."),
    ("inset", "1px 2px 3px 4px", "top, right, bottom and left of a positioned element."),
    ("gap", "1px 2px", "The room between rows and between columns."),
    ("overflow", "hidden auto", "What happens to content that does not fit: x, then y."),
    ("border", "1px solid red", "Width, style and color of the four borders."),
    ("border-top", "1px solid red", "Width, style and color of the top border."),
    ("border-right", "1px solid red", "Width, style and color of the right border."),
    ("border-bottom", "1px solid red", "Width, style and color of the bottom border."),
    ("border-left", "1px solid red", "Width, style and color of the left border."),
    ("border-width", "1px 2px 3px 4px", "The widths of the four borders."),
    ("border-style", "solid dashed solid dashed", "The styles of the four borders."),
    ("border-color", "red green blue black", "The colors of the four borders."),
    ("border-radius", "1px 2px 3px 4px", "The radius of the four corners."),
    ("outline", "1px solid red", "Width, style and color of the outline."),
    ("flex", "1 1 0", "flex-grow, flex-shrink and flex-basis."),
    ("flex-flow", "row wrap", "flex-direction and flex-wrap."),
    ("background", "red", "The background: a color, an image or a gradient."),
    ("font", "bold 12px sans", "Style, weight, size, line height and family of the font."),
    ("transition", "opacity 1s ease 0s", "Which properties change smoothly, for how long, with which easing and delay."),
    ("animation", "spin 1s linear infinite", "A @keyframes animation: name, duration, easing, delay, count, direction, fill mode."),
    ("grid-row", "1 / 2", "The first and the last row line of a grid item."),
    ("grid-column", "1 / 2", "The first and the last column line of a grid item."),
    ("grid-area", "1 / 1 / 2 / 2", "The row and column lines of a grid item, or the name of an area."),
    ("place-items", "center center", "align-items and justify-items."),
    ("place-content", "center center", "align-content and justify-content."),
    ("place-self", "center center", "align-self and justify-self."),
    ("text-decoration", "underline red", "The line, style and color of a text decoration."),
    ("columns", "2 100px", "The count and the width of text columns."),
    ("list-style", "disc inside", "The marker of a list item and where it is."),
];

fn value_text(ui: &Ui, v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.to_string(),
        other => ui.format_value(other),
    }
}

impl Catalog {
    /// Read the registry of `ui`.
    pub fn build(ui: &Ui) -> Catalog {
        let ctx = ui.context();
        let registry = ctx.registry_snapshot();
        let reg = &*registry;
        let name = |a| ctx.atom_name(a).map(|s| s.to_string()).unwrap_or_default();
        let prop_of = |p: &renderfi::PropertyInfo, event: bool| Prop {
            name: name(p.name),
            kind: p.kind.name(),
            values: match &p.kind {
                Kind::Enum(words) => words.iter().map(|w| name(*w)).collect(),
                _ => Vec::new(),
            },
            default: value_text(ui, &p.default),
            doc: p.doc.to_string(),
            category: name(p.category),
            event,
            color: false,
            length: false,
        };
        let mut types = Vec::with_capacity(reg.len());
        let mut css: Vec<Prop> = Vec::new();
        let mut css_index: HashMap<String, usize> = HashMap::new();
        // (a retired type belongs to a plugin that is unloaded)
        for t in reg.ids().filter_map(|id| reg.get(id)).filter(|t| !t.retired) {
            let type_name = name(t.name);
            if type_name.is_empty() {
                continue;
            }
            let group = if t.component {
                Group::Component
            } else if t.doc.contains("Made by") {
                Group::Part
            } else if ELEMENTS.contains(&type_name.as_str()) {
                Group::Element
            } else {
                Group::Widget
            };
            let mut props = Vec::new();
            for p in &t.props {
                let style = STYLE_CATEGORIES.contains(&name(p.category).as_str());
                if style {
                    if let std::collections::hash_map::Entry::Vacant(slot) = css_index.entry(name(p.name)) {
                        slot.insert(css.len());
                        css.push(prop_of(p, false));
                    }
                    continue;
                }
                // an event handler: the type says so, or the name does
                let event = t.events.iter().find(|e| e.handler == p.name);
                let mut prop = prop_of(p, event.is_some());
                prop.event |= prop.name.starts_with("on-") && prop.kind == "string";
                if let Some(e) = event.filter(|_| prop.doc.is_empty()) {
                    prop.doc = e.doc.to_string();
                }
                props.push(prop);
            }
            let base = t.base.and_then(|b| reg.get(b)).map(|b| name(b.name)).unwrap_or_default();
            types.push(Type { name: type_name, base, doc: t.doc.to_string(), group, props });
        }
        types.sort_by(|a, b| a.name.cmp(&b.name));
        // the shorthands: the kinds and words of their parts
        for (short, sample, doc) in SHORTHANDS {
            if css_index.contains_key(short) {
                continue;
            }
            let mut parts: Vec<String> = Vec::new();
            let split = rf_markup::expand_shorthand(short, sample, &mut |n, _| parts.push(n.to_string())) == rf_markup::Expanded::Yes;
            parts.extend(rf_markup::family_longhands(short).iter().map(|s| s.to_string()));
            if !split && parts.is_empty() {
                continue;
            }
            let mut prop = Prop { name: short.to_string(), kind: "shorthand", values: Vec::new(), default: String::new(), doc: doc.to_string(), category: String::new(), event: false, color: false, length: false };
            for part in parts.iter().filter_map(|n| css_index.get(n)).map(|&i| &css[i]) {
                prop.color |= part.kind == "color";
                prop.length |= matches!(part.kind, "length" | "edges");
                for v in &part.values {
                    if !prop.values.contains(v) {
                        prop.values.push(v.clone());
                    }
                }
                if prop.category.is_empty() {
                    prop.category = part.category.clone();
                }
            }
            css_index.insert(short.to_string(), css.len());
            css.push(prop);
        }
        css.sort_by(|a, b| a.name.cmp(&b.name));
        let css_index = css.iter().enumerate().map(|(i, p)| (p.name.clone(), i)).collect();
        let type_index = types.iter().enumerate().map(|(i, t)| (t.name.clone(), i)).collect();
        Catalog { types, css, type_index, css_index, registry }
    }

    /// Is this the catalog of the registry `ui` has now?
    pub fn is_current(&self, ui: &Ui) -> bool {
        Arc::ptr_eq(&self.registry, &ui.context().registry_snapshot())
    }

    pub fn type_named(&self, name: &str) -> Option<&Type> {
        self.type_index.get(name).map(|&i| &self.types[i])
    }

    pub fn css_prop(&self, name: &str) -> Option<&Prop> {
        self.css_index.get(name).map(|&i| &self.css[i])
    }

    /// The attribute `name` of element type `tag`: a property of the type,
    /// else a CSS property (every element takes them as attributes).
    pub fn attribute(&self, tag: &str, name: &str) -> Option<&Prop> {
        self.type_named(tag).and_then(|t| t.prop(name)).or_else(|| self.css_prop(name))
    }

    /// The types markup can write as an element.
    pub fn tags(&self) -> impl Iterator<Item = &Type> {
        self.types.iter().filter(|t| t.group != Group::Part && !NOT_TAGS.contains(&t.name.as_str()))
    }

    /// The names a widget's parts have in `widget::part(name)`: the types
    /// `widget-name` that the widget makes for itself.
    pub fn parts_of(&self, widget: &str) -> Vec<&str> {
        let prefix = format!("{widget}-");
        self.types.iter().filter(|t| t.group == Group::Part).filter_map(|t| t.name.strip_prefix(&prefix)).collect()
    }
}
