//! Property schemas: what an object's properties are, for tools that edit
//! them (the property grid of rf-widgets).
//!
//! A schema is plain data: categories with fields. Each field has a kind
//! (number, bool, enum, color, text, vector...), a label and options such as
//! a range, a unit or a default. There are three ways to get one:
//!
//! - describe an app object in code with the builders here;
//! - [`PropertySchema::of_type`] makes one from a node type's reflection
//!   data (its properties, grouped by their category);
//! - from C, `rfSetPropertySchema`.
//!
//! ```
//! use renderfi::schema::{Category, Field, PropertySchema};
//! let schema = PropertySchema::new()
//!     .category(Category::new("transform", "Transform")
//!         .field(Field::vec3("location", "Location").unit(" m").step(0.1).precision(2))
//!         .field(Field::angle("spin", "Spin")))
//!     .category(Category::new("material", "Material")
//!         .field(Field::color("color", "Base Color").default(0xFFB8_7333u32))
//!         .field(Field::number("roughness", "Roughness").range(0.0, 1.0).step(0.05).slider().default(0.5)));
//! assert_eq!(schema.field("roughness").unwrap().label, "Roughness");
//! assert_eq!(schema.len(), 4);
//! ```
//!
//! A `Ui` keeps schemas by name ([`crate::Ui::set_schema`]), so markup can
//! name one: `<property-grid schema="material"/>`.

use rf_core::{Context, Kind, TypeId, Value, flags};
use std::collections::HashMap;
use std::sync::Arc;

/// The value of a field.
#[derive(Clone, Debug, PartialEq)]
pub enum PropValue {
    Bool(bool),
    Int(i64),
    Number(f64),
    /// Text, a file path, or the value of an enum option.
    Text(String),
    /// Straight alpha 0xAARRGGBB.
    Color(u32),
    Vec2([f64; 2]),
    Vec3([f64; 3]),
    Vec4([f64; 4]),
}

impl PropValue {
    /// The numbers of a number, int or vector value.
    pub fn components(&self) -> &[f64] {
        match self {
            PropValue::Number(v) => std::slice::from_ref(v),
            PropValue::Vec2(v) => v,
            PropValue::Vec3(v) => v,
            PropValue::Vec4(v) => v,
            _ => &[],
        }
    }

    /// A number or an int as f64.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            PropValue::Number(v) => Some(*v),
            PropValue::Int(v) => Some(*v as f64),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            PropValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            PropValue::Text(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_color(&self) -> Option<u32> {
        match self {
            PropValue::Color(c) => Some(*c),
            _ => None,
        }
    }

    /// The value as text, for "Copy value": `1.25`, `1 2 3`, `true`,
    /// `#b87333`, or the text itself.
    pub fn to_text(&self) -> String {
        match self {
            PropValue::Bool(b) => b.to_string(),
            PropValue::Int(i) => i.to_string(),
            PropValue::Text(s) => s.clone(),
            PropValue::Color(c) if c >> 24 == 0xFF => format!("#{:06x}", c & 0x00FF_FFFF),
            PropValue::Color(c) => format!("#{:06x}{:02x}", c & 0x00FF_FFFF, c >> 24),
            v => v.components().iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" "),
        }
    }

    /// A vector of `n` numbers (2 to 4), or a number for 1.
    pub fn from_components(v: &[f64]) -> Option<PropValue> {
        Some(match *v {
            [a] => PropValue::Number(a),
            [a, b] => PropValue::Vec2([a, b]),
            [a, b, c] => PropValue::Vec3([a, b, c]),
            [a, b, c, d] => PropValue::Vec4([a, b, c, d]),
            _ => return None,
        })
    }
}

macro_rules! prop_from {
    ($($t:ty => $v:ident $(as $c:ty)?),*) => {$(
        impl From<$t> for PropValue {
            fn from(v: $t) -> PropValue {
                PropValue::$v(v $(as $c)?)
            }
        }
    )*};
}
prop_from!(bool => Bool, i64 => Int, i32 => Int as i64, f64 => Number, f32 => Number as f64, String => Text, u32 => Color, [f64; 2] => Vec2, [f64; 3] => Vec3, [f64; 4] => Vec4);

impl From<&str> for PropValue {
    fn from(v: &str) -> PropValue {
        PropValue::Text(v.to_string())
    }
}

/// What a field holds, and so which editor it gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// A number: a number field (drag, type), or a slider with [`Field::slider`].
    Number,
    /// A whole number.
    Int,
    /// A checkbox.
    Bool,
    /// One of [`Field::options`]: a drop-down list.
    Enum,
    /// A color picker.
    Color,
    /// A text field.
    Text,
    /// Two, three or four numbers in one row.
    Vec2,
    Vec3,
    Vec4,
    /// A number in degrees.
    Angle,
    /// A file path: a text field and a button that asks the app to browse.
    Path,
    /// A nested object or an array: a row with a twirl; its fields are [`Field::children`].
    Group,
}

impl FieldKind {
    /// How many numbers a row of this kind edits (1 for scalars).
    pub fn components(self) -> usize {
        match self {
            FieldKind::Vec2 => 2,
            FieldKind::Vec3 => 3,
            FieldKind::Vec4 => 4,
            FieldKind::Group => 0,
            _ => 1,
        }
    }

    /// Is the value made of numbers (a number field or a slider edits it)?
    pub fn is_numeric(self) -> bool {
        matches!(self, FieldKind::Number | FieldKind::Int | FieldKind::Angle | FieldKind::Vec2 | FieldKind::Vec3 | FieldKind::Vec4)
    }
}

/// When a field shows: only while another field has a value.
#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    /// The id of the other field.
    pub field: String,
    pub equals: PropValue,
}

/// One property of an object.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The name the app uses for the property. Unique in the schema.
    pub id: String,
    /// Shown in the label column.
    pub label: String,
    /// Language key of the label (like `text-key`). Empty: none.
    pub label_key: String,
    pub kind: FieldKind,
    /// Limits of a number (each number of a vector).
    pub min: f64,
    pub max: f64,
    /// Change per arrow click or key press.
    pub step: f64,
    /// Digits after the point.
    pub precision: u32,
    /// Text after a number, like " m" or "°".
    pub unit: String,
    /// Show a number as a slider (it needs a range).
    pub slider: bool,
    /// The choices of an enum: (value, label).
    pub options: Vec<(String, String)>,
    /// Labels inside the number fields of a vector ("X", "Y", "Z"). Empty: none.
    pub labels: Vec<String>,
    /// The value "Reset" goes back to.
    pub default: Option<PropValue>,
    /// Shown, but not editable.
    pub read_only: bool,
    /// Not shown at all.
    pub hidden: bool,
    /// The label is part of the editor (a checkbox with its text) and the
    /// editor takes the whole row.
    pub inline: bool,
    pub visible_when: Option<Condition>,
    /// Shown as a tooltip on the row.
    pub doc: String,
    /// The fields of a group, or the items of an array.
    pub children: Vec<Field>,
    /// A node type to edit the value with instead of the editor of the
    /// kind (a gradient editor, a curve, a script's own widget). Empty: the
    /// kind's editor. The type needs a `value` and an `on-change` property.
    pub editor: String,
}

impl Field {
    fn new(id: &str, label: &str, kind: FieldKind) -> Field {
        Field {
            id: id.into(),
            label: label.into(),
            label_key: String::new(),
            kind,
            min: -f64::MAX,
            max: f64::MAX,
            step: 0.1,
            precision: 3,
            unit: String::new(),
            slider: false,
            options: Vec::new(),
            labels: Vec::new(),
            default: None,
            read_only: false,
            hidden: false,
            inline: false,
            visible_when: None,
            doc: String::new(),
            children: Vec::new(),
            editor: String::new(),
        }
    }

    /// A number with three digits and a step of 0.1.
    pub fn number(id: &str, label: &str) -> Field {
        Field::new(id, label, FieldKind::Number)
    }

    /// A whole number.
    pub fn int(id: &str, label: &str) -> Field {
        Field { step: 1.0, precision: 0, ..Field::new(id, label, FieldKind::Int) }
    }

    pub fn bool(id: &str, label: &str) -> Field {
        Field::new(id, label, FieldKind::Bool)
    }

    /// One of `options`: (value, label) pairs.
    pub fn choice(id: &str, label: &str, options: &[(&str, &str)]) -> Field {
        Field { options: options.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect(), ..Field::new(id, label, FieldKind::Enum) }
    }

    pub fn color(id: &str, label: &str) -> Field {
        Field::new(id, label, FieldKind::Color)
    }

    pub fn text(id: &str, label: &str) -> Field {
        Field::new(id, label, FieldKind::Text)
    }

    pub fn vec2(id: &str, label: &str) -> Field {
        Field::new(id, label, FieldKind::Vec2)
    }

    pub fn vec3(id: &str, label: &str) -> Field {
        Field::new(id, label, FieldKind::Vec3)
    }

    pub fn vec4(id: &str, label: &str) -> Field {
        Field::new(id, label, FieldKind::Vec4)
    }

    /// An angle in degrees: whole degrees, a step of 5.
    pub fn angle(id: &str, label: &str) -> Field {
        Field { step: 5.0, precision: 0, unit: "°".into(), ..Field::new(id, label, FieldKind::Angle) }
    }

    /// A file path. The grid shows a text field and a browse button.
    pub fn path(id: &str, label: &str) -> Field {
        Field::new(id, label, FieldKind::Path)
    }

    /// A nested object: a row with a twirl and `children` under it.
    pub fn group(id: &str, label: &str, children: Vec<Field>) -> Field {
        Field { children, ..Field::new(id, label, FieldKind::Group) }
    }

    /// An array: a group whose items are made by `item` for 0..len. Give
    /// each item an id of its own (like `format!("points.{i}")`).
    pub fn array(id: &str, label: &str, len: usize, item: impl FnMut(usize) -> Field) -> Field {
        Field::group(id, label, (0..len).map(item).collect())
    }

    pub fn range(mut self, min: f64, max: f64) -> Field {
        self.min = min;
        self.max = max;
        self
    }

    pub fn step(mut self, step: f64) -> Field {
        self.step = step;
        self
    }

    pub fn precision(mut self, digits: u32) -> Field {
        self.precision = digits;
        self
    }

    pub fn unit(mut self, unit: &str) -> Field {
        self.unit = unit.into();
        self
    }

    /// Show the number as a slider. Give it a [`Field::range`].
    pub fn slider(mut self) -> Field {
        self.slider = true;
        self
    }

    /// Labels inside the number fields of a vector: `&["X", "Y", "Z"]`.
    pub fn labels(mut self, labels: &[&str]) -> Field {
        self.labels = labels.iter().map(|l| l.to_string()).collect();
        self
    }

    pub fn default(mut self, value: impl Into<PropValue>) -> Field {
        self.default = Some(value.into());
        self
    }

    pub fn read_only(mut self) -> Field {
        self.read_only = true;
        self
    }

    pub fn hidden(mut self) -> Field {
        self.hidden = true;
        self
    }

    /// The editor takes the whole row and shows the label itself (a
    /// checkbox with its text).
    pub fn inline(mut self) -> Field {
        self.inline = true;
        self
    }

    /// Show the field only while the field `id` has the value `equals`.
    pub fn visible_when(mut self, id: &str, equals: impl Into<PropValue>) -> Field {
        self.visible_when = Some(Condition { field: id.into(), equals: equals.into() });
        self
    }

    pub fn label_key(mut self, key: &str) -> Field {
        self.label_key = key.into();
        self
    }

    pub fn doc(mut self, doc: &str) -> Field {
        self.doc = doc.into();
        self
    }

    /// Edit the value with a node of this type (see [`Field::editor`]).
    pub fn editor(mut self, node_type: &str) -> Field {
        self.editor = node_type.into();
        self
    }

    /// Does `value` fit this field's kind?
    pub fn accepts(&self, value: &PropValue) -> bool {
        matches!(
            (self.kind, value),
            (FieldKind::Number | FieldKind::Angle, PropValue::Number(_))
                | (FieldKind::Int, PropValue::Int(_))
                | (FieldKind::Bool, PropValue::Bool(_))
                | (FieldKind::Enum | FieldKind::Text | FieldKind::Path, PropValue::Text(_))
                | (FieldKind::Color, PropValue::Color(_))
                | (FieldKind::Vec2, PropValue::Vec2(_))
                | (FieldKind::Vec3, PropValue::Vec3(_))
                | (FieldKind::Vec4, PropValue::Vec4(_))
        )
    }

    /// Read a value of this field's kind from text ("Paste value"): the
    /// opposite of [`PropValue::to_text`]. Numbers may carry the unit.
    pub fn parse(&self, text: &str) -> Option<PropValue> {
        let t = text.trim();
        let num = |s: &str| {
            let s = s.trim();
            let s = s.strip_suffix(self.unit.trim()).unwrap_or(s).trim().replace(',', ".");
            s.parse::<f64>().ok().filter(|v| v.is_finite())
        };
        Some(match self.kind {
            FieldKind::Number | FieldKind::Angle => PropValue::Number(num(t)?),
            FieldKind::Int => PropValue::Int(num(t)?.round() as i64),
            FieldKind::Bool => PropValue::Bool(match t {
                "true" | "1" | "on" | "yes" => true,
                "false" | "0" | "off" | "no" => false,
                _ => return None,
            }),
            FieldKind::Enum => PropValue::Text(self.options.iter().find(|(v, l)| v == t || l == t)?.0.clone()),
            FieldKind::Color => PropValue::Color(rf_core::value::parse_color(t)?),
            FieldKind::Text | FieldKind::Path => PropValue::Text(text.to_string()),
            FieldKind::Vec2 | FieldKind::Vec3 | FieldKind::Vec4 => {
                let v: Vec<f64> = t.split(|c: char| c.is_whitespace() || c == ';').filter(|s| !s.is_empty()).map(num).collect::<Option<_>>()?;
                if v.len() != self.kind.components() {
                    return None;
                }
                PropValue::from_components(&v)?
            }
            FieldKind::Group => return None,
        })
    }
}

/// A named section of a schema. A property grid shows it with a header
/// that opens and closes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Category {
    pub id: String,
    pub title: String,
    /// Language key of the title. Empty: none.
    pub title_key: String,
    /// Starts closed.
    pub collapsed: bool,
    pub fields: Vec<Field>,
    /// The id of a node of the UI to show after the rows, inside the
    /// category: it closes and opens with it. Empty: none.
    pub slot: String,
}

impl Category {
    pub fn new(id: &str, title: &str) -> Category {
        Category { id: id.into(), title: title.into(), title_key: String::new(), collapsed: false, fields: Vec::new(), slot: String::new() }
    }

    pub fn field(mut self, field: Field) -> Category {
        self.fields.push(field);
        self
    }

    /// Show the node with this id after the rows of the category (custom
    /// markup: a picture, a button). The grid moves the node into the
    /// category's body, so it closes and opens with the category. Put the
    /// node beside the grid in the markup, not inside it.
    pub fn slot(mut self, node_id: &str) -> Category {
        self.slot = node_id.into();
        self
    }

    pub fn title_key(mut self, key: &str) -> Category {
        self.title_key = key.into();
        self
    }

    /// Start closed (the user opens it with a click on its header).
    pub fn collapsed(mut self) -> Category {
        self.collapsed = true;
        self
    }
}

/// The properties of an object: categories with fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PropertySchema {
    pub categories: Vec<Category>,
}

impl PropertySchema {
    pub fn new() -> PropertySchema {
        PropertySchema::default()
    }

    pub fn category(mut self, category: Category) -> PropertySchema {
        self.categories.push(category);
        self
    }

    /// Every field, parents before their children, in order.
    pub fn fields(&self) -> impl Iterator<Item = &Field> {
        let mut stack: Vec<&Field> = self.categories.iter().rev().flat_map(|c| c.fields.iter().rev()).collect();
        std::iter::from_fn(move || {
            let f = stack.pop()?;
            stack.extend(f.children.iter().rev());
            Some(f)
        })
    }

    /// The field with this id.
    pub fn field(&self, id: &str) -> Option<&Field> {
        self.fields().find(|f| f.id == id)
    }

    /// The number of fields (groups count too).
    pub fn len(&self) -> usize {
        self.fields().count()
    }

    pub fn is_empty(&self) -> bool {
        self.categories.iter().all(|c| c.fields.is_empty())
    }

    /// The schema of a node type, from its reflection data: one field per
    /// property, grouped by the property's category. Properties without a
    /// category go under the name of the type that declared them. The
    /// field ids are the property names.
    pub fn of_type(ctx: &Context, ty: TypeId) -> PropertySchema {
        let mut schema = PropertySchema::new();
        let Some(info) = ctx.registry().get(ty) else { return schema };
        let mut index: HashMap<Arc<str>, usize> = HashMap::new();
        let name = |a| ctx.atom_name(a).unwrap_or_else(|| Arc::from(""));
        for p in &info.props {
            let category = if p.category.is_none() { ctx.registry().get(p.declared_by).map(|t| name(t.name)).unwrap_or_else(|| Arc::from("")) } else { name(p.category) };
            let at = *index.entry(category.clone()).or_insert_with(|| {
                schema.categories.push(Category::new(&category, &category));
                schema.categories.len() - 1
            });
            let id = name(p.name);
            let mut f = match &p.kind {
                Kind::Bool => Field::bool(&id, &id),
                Kind::Int => Field::int(&id, &id),
                Kind::Float => Field::number(&id, &id),
                Kind::String | Kind::Length => Field::text(&id, &id),
                Kind::Color => Field::color(&id, &id),
                Kind::Edges => Field::vec4(&id, &id).step(1.0).precision(0).labels(&["T", "R", "B", "L"]),
                Kind::Enum(values) => {
                    let mut f = Field::new(&id, &id, FieldKind::Enum);
                    f.options = values.iter().map(|&v| (name(v).to_string(), name(v).to_string())).collect();
                    f
                }
            };
            f.default = from_value(ctx, &p.default);
            f.read_only = p.flags & flags::READ_ONLY != 0;
            f.doc = p.doc.to_string();
            schema.categories[at].fields.push(f);
        }
        schema
    }
}

/// A node property value as a field value. Lengths become text ("12px",
/// "auto"), keywords their name, edges four numbers. None for null and
/// node values.
pub fn from_value(ctx: &Context, v: &Value) -> Option<PropValue> {
    Some(match v {
        Value::Bool(b) => PropValue::Bool(*b),
        Value::Int(i) => PropValue::Int(*i),
        Value::Float(f) => PropValue::Number(*f),
        Value::String(s) => PropValue::Text(s.to_string()),
        Value::Color(c) => PropValue::Color(*c),
        Value::Length(l) => PropValue::Text(l.to_string()),
        Value::Edges(e) => PropValue::Vec4(e.map(f64::from)),
        Value::Atom(a) => PropValue::Text(ctx.atom_name(*a)?.to_string()),
        Value::Null | Value::Node(_) => return None,
    })
}

/// A field value as a node property value (the engine converts text to
/// lengths and keywords when it is set).
pub fn to_value(v: &PropValue) -> Value {
    match v {
        PropValue::Bool(b) => Value::Bool(*b),
        PropValue::Int(i) => Value::Int(*i),
        PropValue::Number(f) => Value::Float(*f),
        PropValue::Text(s) => Value::from(s.as_str()),
        PropValue::Color(c) => Value::Color(*c),
        PropValue::Vec4(e) => Value::Edges(e.map(|x| x as f32)),
        PropValue::Vec2(_) | PropValue::Vec3(_) => Value::Null,
    }
}

impl crate::Ui {
    /// Keep a schema under a name. `<property-grid schema="name"/>` shows
    /// it, and follows when the name gets another schema.
    pub fn set_schema(&mut self, name: &str, schema: PropertySchema) {
        self.schemas.version += 1;
        self.schemas.by_name.insert(name.to_string(), (Arc::new(schema), self.schemas.version));
    }

    /// The schema kept under `name`, and a number that changes when the
    /// name gets another schema.
    pub fn schema(&self, name: &str) -> Option<(&Arc<PropertySchema>, u64)> {
        self.schemas.by_name.get(name).map(|(s, v)| (s, *v))
    }

    pub fn remove_schema(&mut self, name: &str) {
        self.schemas.by_name.remove(name);
    }
}

/// The schemas of a `Ui` by name.
#[derive(Default)]
pub(crate) struct Schemas {
    by_name: HashMap<String, (Arc<PropertySchema>, u64)>,
    version: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_finds() {
        let s = PropertySchema::new()
            .category(Category::new("a", "A").field(Field::number("x", "X").range(0.0, 1.0)).field(Field::group("g", "G", vec![Field::bool("on", "On"), Field::text("name", "Name")])))
            .category(Category::new("b", "B").collapsed().field(Field::array("pts", "Points", 3, |i| Field::vec2(&format!("pts.{i}"), &i.to_string()))));
        assert_eq!(s.fields().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["x", "g", "on", "name", "pts", "pts.0", "pts.1", "pts.2"]);
        assert_eq!(s.field("name").unwrap().kind, FieldKind::Text);
        assert!(s.field("nope").is_none());
        assert_eq!(s.len(), 8);
    }

    #[test]
    fn text_round_trip() {
        let cases = [
            (Field::number("n", "").unit(" m"), PropValue::Number(1.25), "1.25"),
            (Field::int("i", ""), PropValue::Int(-3), "-3"),
            (Field::bool("b", ""), PropValue::Bool(true), "true"),
            (Field::color("c", ""), PropValue::Color(0xFFB8_7333), "#b87333"),
            (Field::vec3("v", ""), PropValue::Vec3([1.0, 2.5, -3.0]), "1 2.5 -3"),
            (Field::choice("e", "", &[("a", "Apple"), ("b", "Pear")]), PropValue::Text("b".into()), "b"),
            (Field::text("t", ""), PropValue::Text("hi there".into()), "hi there"),
        ];
        for (field, value, text) in cases {
            assert_eq!(value.to_text(), text);
            assert_eq!(field.parse(text), Some(value.clone()), "{text}");
            assert!(field.accepts(&value));
        }
        assert_eq!(Field::number("n", "").unit(" m").parse("2,5 m"), Some(PropValue::Number(2.5)));
        assert_eq!(Field::choice("e", "", &[("a", "Apple")]).parse("Apple"), Some(PropValue::Text("a".into())));
        assert_eq!(Field::vec3("v", "").parse("1 2"), None);
        assert_eq!(Field::bool("b", "").parse("maybe"), None);
    }

    #[test]
    fn schema_of_a_node_type() {
        let ui = crate::Ui::with_threads(1);
        let ctx = ui.context();
        let ty = ctx.registry().find(ctx.intern("text")).unwrap();
        let s = PropertySchema::of_type(ctx, ty);
        let titles: Vec<&str> = s.categories.iter().map(|c| c.title.as_str()).collect();
        assert!(titles.starts_with(&["Layout", "Flex", "Grid", "Appearance", "Text"]), "{titles:?}");
        assert!(titles.contains(&"text"), "the type's own properties: {titles:?}");
        let width = s.field("width").unwrap();
        assert_eq!((width.kind, width.default.clone()), (FieldKind::Text, Some(PropValue::Text("auto".into()))));
        let dir = s.field("flex-direction").unwrap();
        assert_eq!(dir.kind, FieldKind::Enum);
        assert!(dir.options.iter().any(|o| o.0 == "column"));
        assert_eq!(s.field("padding").unwrap().kind, FieldKind::Vec4);
        assert_eq!(s.field("opacity").unwrap().default, Some(PropValue::Number(1.0)));
    }
}
