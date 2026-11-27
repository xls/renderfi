//! The palette: what can be put into a UI, read from the type registry
//! (reflection), with the app's markup components.

use renderfi::{Kind, Ui, Value};

/// One property of a palette entry's type.
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteProp {
    pub name: String,
    /// `bool`, `int`, `float`, `string`, `color`, `length`, `edges`, `enum`.
    pub kind: &'static str,
    /// The words of an enum.
    pub values: Vec<String>,
    pub default: String,
    pub doc: String,
    pub category: String,
}

/// One thing the palette offers.
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteEntry {
    /// The element type's name.
    pub name: String,
    /// `Components` (markup components of the app), `Elements` (the
    /// engine's own types) or `Widgets`.
    pub group: &'static str,
    pub doc: String,
    /// The markup that is inserted.
    pub markup: String,
    /// The type's own properties (not the styles every element has).
    pub props: Vec<PaletteProp>,
}

/// The categories of the style properties: every element has them, so
/// the palette does not list them per type.
const STYLE_CATEGORIES: [&str; 7] = ["Layout", "Flex", "Grid", "Appearance", "Text", "Animation", "Scrolling"];

/// Types that only work inside something else, or are no elements of
/// their own.
const HIDDEN: [&str; 7] = ["node", "include", "repeat", "span", "b", "i", "code"];

/// The engine's own element types. Every other type is a widget (a
/// library or the app registered it) or a markup component.
const ELEMENTS: [&str; 8] = ["box", "text", "input", "textarea", "image", "svg", "canvas", "splitter"];

fn value_text(ui: &Ui, v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.to_string(),
        other => ui.format_value(other),
    }
}

/// Every element type that can be inserted, components first, then by name.
pub fn palette(ui: &Ui) -> Vec<PaletteEntry> {
    let ctx = ui.context();
    let reg = ctx.registry();
    let name = |a| ctx.atom_name(a).map(|s| s.to_string()).unwrap_or_default();
    let text = ctx.lookup_atom("text");
    let input = ctx.lookup_atom("input").and_then(|a| reg.find(a));
    let mut out = Vec::new();
    for t in reg.ids().filter_map(|id| reg.get(id)) {
        let type_name = name(t.name);
        // (the parts that a widget makes for itself say so in their doc)
        if type_name.is_empty() || HIDDEN.contains(&type_name.as_str()) || t.doc.contains("Made by the widget") {
            continue;
        }
        let group = if t.component {
            "Components"
        } else if ELEMENTS.contains(&type_name.as_str()) {
            "Elements"
        } else {
            "Widgets"
        };
        let props: Vec<PaletteProp> = t
            .props
            .iter()
            .filter(|p| !STYLE_CATEGORIES.contains(&name(p.category).as_str()) && (p.declared_by == t.id || t.component))
            .map(|p| PaletteProp {
                name: name(p.name),
                kind: p.kind.name(),
                values: match &p.kind {
                    Kind::Enum(words) => words.iter().map(|w| name(*w)).collect(),
                    _ => Vec::new(),
                },
                default: value_text(ui, &p.default),
                doc: p.doc.to_string(),
                category: name(p.category),
            })
            .collect();
        // an element that shows text starts with some; a container starts empty
        let shows_text = text.is_some_and(|a| t.property(a).is_some()) && !input.is_some_and(|i| reg.is_a(t.id, i)) && !t.component;
        let markup = match (type_name.as_str(), shows_text) {
            ("text", _) => "<text>Text</text>".to_string(),
            ("box", _) => "<box style=\"min-width: 40; min-height: 24\"></box>".to_string(),
            (n, true) => {
                let mut label: String = n.replace('-', " ");
                if let Some(first) = label.get_mut(0..1) {
                    first.make_ascii_uppercase();
                }
                format!("<{n}>{label}</{n}>")
            }
            (n, false) => format!("<{n}/>"),
        };
        out.push(PaletteEntry { name: type_name, group, doc: t.doc.to_string(), markup, props });
    }
    let rank = |g: &str| ["Components", "Elements", "Widgets"].iter().position(|x| *x == g).unwrap_or(3);
    out.sort_by(|a, b| (rank(a.group), &a.name).cmp(&(rank(b.group), &b.name)));
    out
}
