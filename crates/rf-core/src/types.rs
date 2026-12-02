//! Runtime reflection: node types, their properties, and value coercion.
//!
//! Built-in types come from the spec (`builtin.rs`); scripts and native code
//! register more at runtime with [`TypeDesc`]. Both end up as identical
//! [`TypeInfo`] entries: nothing distinguishes a built-in type from a custom one.

use crate::atom::{Atom, Interner};
use crate::error::Error;
use crate::value::{Length, Value, parse_color, parse_edges};
use std::collections::HashMap;
use std::sync::Arc;

pub mod flags {
    pub const LAYOUT: u32 = 1;
    pub const PAINT: u32 = 2;
    pub const INHERITED: u32 = 4;
    pub const ANIMATABLE: u32 = 8;
    pub const READ_ONLY: u32 = 16;
}

/// Property kind as written in the spec (static strings).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PropKind {
    Bool,
    Int,
    Float,
    String,
    Color,
    Length,
    Edges,
    Enum(&'static [&'static str]),
}

pub struct BuiltinType {
    pub name: &'static str,
    pub base: Option<&'static str>,
    pub doc: &'static str,
    pub props: &'static [BuiltinProp],
    pub events: &'static [BuiltinEvent],
}

/// An event a built-in type sends (an `event` line of the spec).
pub struct BuiltinEvent {
    pub name: &'static str,
    pub handler: &'static str,
    pub payload: Option<PropKind>,
    pub doc: &'static str,
}

pub struct BuiltinProp {
    pub name: &'static str,
    pub kind: PropKind,
    pub default: &'static str,
    pub flags: u32,
    /// The group the property belongs to in tools ("Layout", "Text"...). May be empty.
    pub category: &'static str,
    pub doc: &'static str,
}

impl PropKind {
    /// The run-time kind (enum keywords interned).
    pub fn to_kind(self, interner: &mut Interner) -> Kind {
        match self {
            PropKind::Bool => Kind::Bool,
            PropKind::Int => Kind::Int,
            PropKind::Float => Kind::Float,
            PropKind::String => Kind::String,
            PropKind::Color => Kind::Color,
            PropKind::Length => Kind::Length,
            PropKind::Edges => Kind::Edges,
            PropKind::Enum(vals) => Kind::Enum(vals.iter().map(|v| interner.intern(v)).collect()),
        }
    }
}

/// Property kind at runtime.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Bool,
    Int,
    Float,
    String,
    Color,
    Length,
    Edges,
    /// Allowed keywords.
    Enum(Vec<Atom>),
}

impl Kind {
    pub fn name(&self) -> &'static str {
        match self {
            Kind::Bool => "bool",
            Kind::Int => "int",
            Kind::Float => "float",
            Kind::String => "string",
            Kind::Color => "color",
            Kind::Length => "length",
            Kind::Edges => "edges",
            Kind::Enum(_) => "enum",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeId(pub u32);

#[derive(Clone, Debug)]
pub struct PropertyInfo {
    pub name: Atom,
    pub kind: Kind,
    pub default: Value,
    pub flags: u32,
    pub doc: Arc<str>,
    /// The group the property belongs to in tools such as a property grid
    /// ("Layout", "Text"...). The none atom: no category.
    pub category: Atom,
    /// Type that declared it.
    pub declared_by: TypeId,
}

/// An event a type's nodes send as an action (`Action::event` names it).
#[derive(Clone, Debug)]
pub struct EventInfo {
    /// "click", "drag-start", or a name a native widget emits.
    pub name: Atom,
    /// The handler property that holds the action name ("on-click"); the none atom for none.
    pub handler: Atom,
    /// What the action's payload holds; `None`: nothing (a null value).
    pub payload: Option<Kind>,
    pub doc: Arc<str>,
    /// Type that declared it.
    pub declared_by: TypeId,
}

/// An event of a type registered at run time.
#[derive(Clone, Debug)]
pub struct EventDesc {
    pub name: String,
    /// The handler property, or empty for none.
    pub handler: String,
    pub payload: Option<Kind>,
    pub doc: String,
}

#[derive(Clone, Debug)]
pub struct TypeInfo {
    pub id: TypeId,
    pub name: Atom,
    pub base: Option<TypeId>,
    pub doc: Arc<str>,
    /// All properties, base type first (index == C API property index).
    pub props: Vec<PropertyInfo>,
    /// The events its nodes send as actions, base type first (index == C API event index).
    pub events: Vec<EventInfo>,
    /// atom id -> property index + 1 (0 = none). Atoms are small dense
    /// integers, so this is a plain array: lookups are O(1) with no hashing.
    slots: Vec<u32>,
    /// A markup component: its nodes have an inside made from a template,
    /// with scoped styles (renderfi's component.rs sets it).
    pub component: bool,
    /// The owner that registered it is gone (a plugin was unloaded): the
    /// type keeps its id for a later reload, but tools such as completion
    /// do not offer it. Registering the type again clears it.
    pub retired: bool,
    /// The style its nodes start from, made when first needed.
    pub(crate) style_base: std::sync::OnceLock<crate::style::StyleBase>,
}

impl TypeInfo {
    pub fn property(&self, name: Atom) -> Option<&PropertyInfo> {
        match self.slots.get(name.0 as usize) {
            Some(&i) if i > 0 => Some(&self.props[i as usize - 1]),
            _ => None,
        }
    }
}

/// Description of a type to register at runtime.
#[derive(Clone, Debug)]
pub struct TypeDesc {
    pub name: String,
    pub base: Option<String>,
    pub doc: String,
    pub props: Vec<PropDesc>,
    /// New events (the base type's are kept; one with the same name replaces it).
    pub events: Vec<EventDesc>,
}

#[derive(Clone, Debug)]
pub struct PropDesc {
    pub name: String,
    pub kind: Kind,
    pub default: Value,
    pub flags: u32,
    pub doc: String,
    /// Optional: the group the property belongs to in tools such as a
    /// property grid ("Layout", "Material"...). Empty: none.
    pub category: String,
}

impl PropDesc {
    /// A property with no flags, no doc and no category.
    pub fn new(name: &str, kind: Kind, default: impl Into<Value>) -> PropDesc {
        PropDesc { name: name.into(), kind, default: default.into(), flags: 0, doc: String::new(), category: String::new() }
    }

    pub fn with_flags(mut self, flags: u32) -> PropDesc {
        self.flags = flags;
        self
    }

    pub fn with_doc(mut self, doc: &str) -> PropDesc {
        self.doc = doc.into();
        self
    }

    /// Put the property in a group for tools (a property grid shows one section per category).
    pub fn with_category(mut self, category: &str) -> PropDesc {
        self.category = category.into();
        self
    }
}

#[derive(Clone, Debug, Default)]
pub struct Registry {
    types: Vec<Arc<TypeInfo>>,
    by_name: rf_util::FastMap<Atom, TypeId>,
    /// The `node` type, kept here because style code asks for it per property.
    node: Option<TypeId>,
}

impl Registry {
    pub fn with_builtins(interner: &mut Interner) -> Registry {
        let mut r = Registry::default();
        for bt in crate::builtin::TYPES {
            let props = bt
                .props
                .iter()
                .map(|p| {
                    let kind = p.kind.to_kind(interner);
                    let default = coerce(&Value::from(p.default), &kind, interner)
                        .unwrap_or_else(|_| panic!("spec default of {}.{} does not parse", bt.name, p.name));
                    PropDesc { name: p.name.into(), kind, default, flags: p.flags, doc: p.doc.into(), category: p.category.into() }
                })
                .collect();
            let events = bt
                .events
                .iter()
                .map(|e| EventDesc { name: e.name.into(), handler: e.handler.into(), payload: e.payload.map(|k| k.to_kind(interner)), doc: e.doc.into() })
                .collect();
            let desc = TypeDesc {
                name: bt.name.into(),
                base: bt.base.map(str::to_string),
                doc: bt.doc.into(),
                props,
                events,
            };
            r.register(desc, interner).expect("built-in types are valid");
        }
        r
    }

    /// Register (or, for hot reload, replace) a type. Replacing keeps the id.
    pub fn register(&mut self, desc: TypeDesc, interner: &mut Interner) -> Result<TypeId, Error> {
        let name = interner.intern(&desc.name);
        if name.is_none() {
            return Err(Error::InvalidArgument("type name is empty"));
        }
        let base = match &desc.base {
            Some(b) => {
                let a = interner.intern(b);
                Some(*self.by_name.get(&a).ok_or_else(|| self.unknown_type(b, interner))?)
            }
            None => None,
        };
        let id = match self.by_name.get(&name) {
            Some(&existing) => existing,
            None => TypeId(self.types.len() as u32 + 1),
        };
        // No cycle of base types: every walk up the base chain must end.
        // The chains in the registry have an end already, so one walk from
        // the new base is enough (a type registered again keeps its id).
        if base.is_some_and(|b| self.is_a(b, id)) {
            return Err(Error::InvalidArgument("a type cannot derive from itself, or from a type that derives from it"));
        }
        let mut props: Vec<PropertyInfo> = match base {
            Some(b) => self.get(b).map(|t| t.props.clone()).unwrap_or_default(),
            None => Vec::new(),
        };
        let mut index: HashMap<Atom, usize> = props.iter().enumerate().map(|(i, p)| (p.name, i)).collect();
        for p in desc.props {
            let pname = interner.intern(&p.name);
            if pname.is_none() {
                return Err(Error::InvalidArgument("property name is empty"));
            }
            let default = coerce(&p.default, &p.kind, interner)?;
            let category = interner.intern(&p.category);
            let mut info = PropertyInfo { name: pname, kind: p.kind, default, flags: p.flags, doc: p.doc.into(), category, declared_by: id };
            match index.get(&pname) {
                // override base default/doc; an override that names no
                // category or doc keeps the base's: a new default of
                // `width` is still a style property (Layout), not the type's own
                Some(&i) => {
                    let base = &props[i];
                    if p.category.is_empty() {
                        info.category = base.category;
                    }
                    if info.doc.is_empty() {
                        info.doc = base.doc.clone();
                    }
                    props[i] = info;
                }
                None => {
                    index.insert(pname, props.len());
                    props.push(info);
                }
            }
        }
        let max = props.iter().map(|p| p.name.0 as usize).max().unwrap_or(0);
        let mut slots = vec![0u32; max + 1];
        for (i, p) in props.iter().enumerate() {
            slots[p.name.0 as usize] = i as u32 + 1;
        }
        let mut events: Vec<EventInfo> = match base {
            Some(b) => self.get(b).map(|t| t.events.clone()).unwrap_or_default(),
            None => Vec::new(),
        };
        for e in desc.events {
            let ename = interner.intern(&e.name);
            if ename.is_none() {
                return Err(Error::InvalidArgument("event name is empty"));
            }
            let info = EventInfo { name: ename, handler: interner.intern(&e.handler), payload: e.payload, doc: e.doc.into(), declared_by: id };
            match events.iter_mut().find(|x| x.name == ename) {
                Some(x) => *x = info,
                None => events.push(info),
            }
        }
        let info = Arc::new(TypeInfo { id, name, base, doc: desc.doc.into(), props, events, slots, component: false, retired: false, style_base: Default::default() });
        if (id.0 as usize) <= self.types.len() {
            self.types[id.0 as usize - 1] = info;
        } else {
            self.types.push(info);
            self.by_name.insert(name, id);
            if name == crate::builtin::atoms::NODE {
                self.node = Some(id);
            }
        }
        Ok(id)
    }

    /// Mark a type as a markup component (see `TypeInfo::component`).
    pub fn set_component(&mut self, id: TypeId, on: bool) {
        if let Some(t) = id.0.checked_sub(1).and_then(|i| self.types.get_mut(i as usize)) {
            Arc::make_mut(t).component = on;
        }
    }

    /// Mark a type as retired (see `TypeInfo::retired`).
    pub fn set_retired(&mut self, id: TypeId, on: bool) {
        if let Some(t) = id.0.checked_sub(1).and_then(|i| self.types.get_mut(i as usize)) {
            Arc::make_mut(t).retired = on;
        }
    }

    /// Some type has the property `prop`. (A name can be an atom for other
    /// reasons: an event, a keyword.)
    pub fn is_property_of_some_type(&self, prop: Atom) -> bool {
        self.types.iter().any(|t| t.property(prop).is_some())
    }

    pub fn get(&self, id: TypeId) -> Option<&Arc<TypeInfo>> {
        if id.0 == 0 {
            return None;
        }
        self.types.get(id.0 as usize - 1)
    }

    /// The base type `node` (same as `find(atoms::NODE)`, without the lookup).
    pub fn node_type(&self) -> Option<TypeId> {
        self.node
    }

    /// The error for a type name that is not registered: it carries the
    /// name and the closest registered name.
    #[cold]
    pub fn unknown_type(&self, name: &str, interner: &Interner) -> Error {
        let names: Vec<&str> = self.types.iter().filter_map(|t| interner.name(t.name)).map(|n| &**n).collect();
        Error::unknown_type(name, names)
    }

    /// The error for a property that type `ty` does not have: it carries
    /// both names and the closest property of the type.
    #[cold]
    pub fn unknown_property(&self, ty: TypeId, prop: Atom, interner: &Interner) -> Error {
        let name = interner.name(prop).map_or("", |n| &**n);
        match self.get(ty) {
            Some(t) => Error::unknown_property(interner.name(t.name).map_or("", |n| &**n), name, t.props.iter().filter_map(|p| interner.name(p.name)).map(|n| &**n)),
            None => self.unknown_type_id(ty),
        }
    }

    /// The error for a type id that no type has.
    #[cold]
    pub fn unknown_type_id(&self, ty: TypeId) -> Error {
        Error::UnknownType { name: format!("#{}", ty.0).into(), nearest: None }
    }

    pub fn find(&self, name: Atom) -> Option<TypeId> {
        self.by_name.get(&name).copied()
    }

    pub fn ids(&self) -> impl Iterator<Item = TypeId> + '_ {
        (1..=self.types.len() as u32).map(TypeId)
    }

    pub fn len(&self) -> usize {
        self.types.len()
    }

    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }

    /// True when `ty` is `base` or derives from it.
    pub fn is_a(&self, mut ty: TypeId, base: TypeId) -> bool {
        loop {
            if ty == base {
                return true;
            }
            match self.get(ty).and_then(|t| t.base) {
                Some(b) => ty = b,
                None => return false,
            }
        }
    }
}

/// [`coerce`] for the property `name`: the few properties whose CSS text
/// reads differently from other properties of their kind.
pub fn coerce_prop(name: Atom, v: &Value, kind: &Kind, interner: &mut Interner) -> Result<Value, Error> {
    match (name, v) {
        // `line-height: 20px` is 20 px; a plain number is a multiple of the font size
        (crate::builtin::atoms::LINE_HEIGHT, Value::String(s)) if s.trim_end().len() > 2 && s.trim_end().as_bytes()[s.trim_end().len() - 2..].eq_ignore_ascii_case(b"px") => {
            let l = Length::parse(&s.trim().to_ascii_lowercase()).ok_or_else(|| Error::mismatch(kind.name(), v.kind_name()))?;
            Ok(Value::Length(l))
        }
        // `line-height: normal` is -1: the height from the font
        (crate::builtin::atoms::LINE_HEIGHT, Value::String(s)) if s.trim().eq_ignore_ascii_case("normal") => Ok(Value::Float(-1.0)),
        // `vertical-align: 4px` or `20%` raises by that much; else a keyword
        (crate::builtin::atoms::VERTICAL_ALIGN, Value::String(s)) if s.trim_start().starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.')) || s.contains('(') => {
            let l = Length::parse(s).filter(|l| l.unit != crate::value::LengthUnit::Auto).ok_or_else(|| Error::mismatch(kind.name(), v.kind_name()))?;
            Ok(Value::Length(l))
        }
        (crate::builtin::atoms::VERTICAL_ALIGN, Value::Length(l)) if l.value.is_finite() => Ok(Value::Length(*l)),
        // `aspect-ratio: 16 / 9` is the number 16 / 9; `auto` is 0 (none)
        (crate::builtin::atoms::ASPECT_RATIO, Value::String(s)) => {
            let ratio = aspect_ratio(s).ok_or_else(|| Error::mismatch(kind.name(), v.kind_name()))?;
            Ok(Value::Float(ratio))
        }
        // `column-count: auto` is 0
        (crate::builtin::atoms::COLUMN_COUNT, Value::String(s)) if s.trim().eq_ignore_ascii_case("auto") => Ok(Value::Int(0)),
        // `gap: normal` is "not set" (a negative number): 0, or 1em between columns
        (crate::builtin::atoms::GAP | crate::builtin::atoms::COLUMN_GAP | crate::builtin::atoms::ROW_GAP, Value::String(s)) if s.trim().eq_ignore_ascii_case("normal") => Ok(Value::Float(-1.0)),
        (crate::builtin::atoms::COLUMN_RULE_WIDTH, Value::String(s)) if s.trim().eq_ignore_ascii_case("thin") => Ok(Value::Float(1.0)),
        (crate::builtin::atoms::COLUMN_RULE_WIDTH, Value::String(s)) if s.trim().eq_ignore_ascii_case("medium") => Ok(Value::Float(3.0)),
        (crate::builtin::atoms::COLUMN_RULE_WIDTH, Value::String(s)) if s.trim().eq_ignore_ascii_case("thick") => Ok(Value::Float(5.0)),
        // `background-gradient-to: none` turns the gradient off
        // (`transparent` is a gradient to transparent)
        (crate::builtin::atoms::BACKGROUND_GRADIENT_TO, Value::String(s)) if s.trim().eq_ignore_ascii_case("none") => Ok(Value::Atom(crate::builtin::atoms::NONE)),
        // `quotes`: auto, none, match-parent or pairs of strings
        (crate::builtin::atoms::QUOTES, Value::String(s)) if !quotes_value(s) => Err(Error::mismatch("auto, none or pairs of strings", "string")),
        _ => coerce(v, kind, interner),
    }
}

/// The number a math function gives (`calc(88 + 1)`, `calc(2 * 3)`), when
/// it is a plain number (no unit, no percentage). `None` for other text.
pub fn math_number(s: &str) -> Option<f64> {
    let s = s.trim();
    if !s.contains('(') {
        return None;
    }
    Length::parse(s).filter(|l| l.unit == crate::value::LengthUnit::Px && l.value.is_finite()).map(|l| l.value as f64)
}

/// `text` with each `calc()`, `min()`, `max()` or `clamp()` that gives a
/// plain number put in as that number, rounded to a whole number (the line
/// numbers of `grid-row`: `span calc(1 + 1)`).
pub fn whole_numbers(text: &str) -> std::borrow::Cow<'_, str> {
    const FUNCTIONS: [&str; 4] = ["calc(", "min(", "max(", "clamp("];
    if !FUNCTIONS.iter().any(|f| text.contains(f)) {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = FUNCTIONS.iter().filter_map(|f| rest.find(f)).min() {
        out.push_str(&rest[..i]);
        let open = rest[i..].find('(').map_or(i, |o| i + o);
        let mut depth = 0;
        let end = rest[open..].char_indices().find_map(|(k, c)| {
            depth += (c == '(') as i32 - (c == ')') as i32;
            (depth == 0).then_some(open + k + 1)
        });
        let Some(end) = end else { break };
        match math_number(&rest[i..end]) {
            Some(n) => out.push_str(&format!("{}", n.round() as i64)),
            None => out.push_str(&rest[i..end]),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    std::borrow::Cow::Owned(out)
}

/// A value of `quotes`: `auto`, `none`, `match-parent`, or an even number
/// of quoted strings.
fn quotes_value(s: &str) -> bool {
    let s = s.trim();
    if ["auto", "none", "match-parent", "inherit", "initial", "unset", "revert", "revert-layer"].iter().any(|k| s.eq_ignore_ascii_case(k)) || s.contains("var(") {
        return true;
    }
    let (mut count, mut rest) = (0usize, s);
    while let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
        // the end of this string (a backslash escapes the next char)
        let mut end = None;
        let mut chars = rest[1..].char_indices();
        while let Some((i, c)) = chars.next() {
            if c == '\\' {
                chars.next();
            } else if c == q {
                end = Some(1 + i + 1);
                break;
            }
        }
        let Some(end) = end else { return false };
        count += 1;
        rest = rest[end..].trim_start();
    }
    rest.is_empty() && count > 0 && count % 2 == 0
}

/// `auto`, `1.5`, `16 / 9` or `auto 16 / 9` as width / height; 0 for `auto`.
fn aspect_ratio(s: &str) -> Option<f64> {
    let s = s.trim().to_ascii_lowercase();
    let s = s.strip_prefix("auto").map_or(s.as_str(), str::trim_start);
    if s.is_empty() {
        return Some(0.0);
    }
    let number = |t: &str| t.trim().parse::<f64>().ok().or_else(|| math_number(t));
    // (a `/` inside a math function is its own)
    let (w, h) = match crate::effects::split_top(s, '/')[..] {
        [w, h] => (number(w)?, number(h)?),
        [w] => (number(w)?, 1.0),
        _ => return None,
    };
    (w.is_finite() && h.is_finite() && w >= 0.0 && h >= 0.0).then(|| if h > 0.0 { w / h } else { 0.0 })
}

/// Convert `v` to a property of `kind`, the way CSS and scripts expect:
/// numbers become pixel lengths, "4 8" becomes edges, "#fff" a color,
/// keywords are checked against the allowed values.
pub fn coerce(v: &Value, kind: &Kind, interner: &mut Interner) -> Result<Value, Error> {
    let mismatch = || Error::mismatch(kind.name(), v.kind_name());
    // a value with brackets nested deeper than the limit is no value: the
    // value parsers call themselves once per level. (Plain text is not parsed.)
    if let Value::String(s) = v
        && !matches!(kind, Kind::String)
        && rf_util::text::nested_deeper_than(s, rf_util::text::MAX_NESTING)
    {
        return Err(mismatch());
    }
    Ok(match (kind, v) {
        (_, Value::Null) => Value::Null,
        (Kind::Bool, Value::Bool(b)) => Value::Bool(*b),
        (Kind::Bool, Value::Int(i)) if *i == 0 || *i == 1 => Value::Bool(*i == 1),
        (Kind::Bool, Value::String(s)) => match &**s {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => return Err(mismatch()),
        },
        (Kind::Int, Value::Int(i)) => Value::Int(*i),
        (Kind::Int, Value::Float(f)) if f.fract() == 0.0 && f.is_finite() => Value::Int(*f as i64),
        // (a whole number, or math that gives a number: `calc(88 + 1)`, rounded to the nearest)
        (Kind::Int, Value::String(s)) => Value::Int(s.trim().parse().ok().or_else(|| math_number(s).map(|n| n.round() as i64)).ok_or_else(mismatch)?),
        (Kind::Float, Value::Float(f)) if f.is_finite() => Value::Float(*f),
        (Kind::Float, Value::Int(i)) => Value::Float(*i as f64),
        (Kind::Float, Value::String(s)) => match s.trim().strip_suffix("px").unwrap_or(s.trim()).parse::<f64>() {
            Ok(f) if f.is_finite() => Value::Float(f),
            Ok(_) => return Err(mismatch()),
            // a number with another unit, a percentage or math: it becomes
            // a number when the style is computed (`2em`, `50%`, `calc()`)
            Err(_) => match Length::parse(s) {
                // (math that gives a plain number is that number)
                Some(l) if l.unit == crate::value::LengthUnit::Px && l.value.is_finite() => Value::Float(l.value as f64),
                Some(l) if l.is_number() => Value::Length(l),
                _ => return Err(mismatch()),
            },
        },
        (Kind::Float, Value::Length(l)) if l.value.is_finite() && l.is_number() => Value::Length(*l),
        (Kind::String, Value::String(s)) => Value::String(s.clone()),
        (Kind::Color, Value::Color(c)) => Value::Color(*c),
        (Kind::Color, Value::Int(i)) => Value::Color(*i as u32),
        // `currentColor` stays a keyword: the text color is known when the style is computed
        // (`auto` is the same: `caret-color: auto` is the text color)
        (Kind::Color, Value::String(s)) if s.trim().eq_ignore_ascii_case("currentcolor") || s.trim().eq_ignore_ascii_case("auto") => Value::Atom(crate::builtin::atoms::CURRENTCOLOR),
        (Kind::Color, Value::Atom(a)) if *a == crate::builtin::atoms::CURRENTCOLOR => Value::Atom(*a),
        // a color that reads the node (`light-dark()`, `rgb(from currentColor ...)`)
        // stays text: it is read again when the style is computed
        (Kind::Color, Value::String(s)) => match crate::color::with_context(crate::color::ColorContext::default(), || parse_color(s)) {
            (Some(_), read) if read != 0 => Value::String(s.clone()),
            (Some(c), _) => Value::Color(c),
            (None, _) => return Err(mismatch()),
        },
        (Kind::Length, Value::Length(l)) if l.value.is_finite() => Value::Length(*l),
        (Kind::Length, Value::Float(f)) if f.is_finite() => Value::Length(Length::px(*f as f32)),
        (Kind::Length, Value::Int(i)) => Value::Length(Length::px(*i as f32)),
        (Kind::Length, Value::String(s)) => Value::Length(Length::parse(s).ok_or_else(mismatch)?),
        (Kind::Length, Value::Atom(a)) if *a == crate::builtin::atoms::AUTO => Value::Length(Length::AUTO),
        (Kind::Edges, Value::Edges(e)) if e.iter().all(|x| x.is_finite()) => Value::Edges(*e),
        (Kind::Edges, Value::Float(f)) if f.is_finite() => Value::Edges([*f as f32; 4]),
        (Kind::Edges, Value::Int(i)) => Value::Edges([*i as f32; 4]),
        (Kind::Edges, Value::String(s)) => Value::Edges(parse_edges(s).ok_or_else(mismatch)?),
        (Kind::Enum(allowed), Value::Atom(a)) if allowed.contains(a) => Value::Atom(*a),
        (Kind::Enum(allowed), Value::String(s)) => match interner.lookup(s.trim()).filter(|a| allowed.contains(a)) {
            Some(a) => Value::Atom(a),
            // an enum of numbers (font-weight: 100 ... 900) takes any whole
            // number from 1 to 1000 (variable fonts)
            None => match s.trim().parse::<f64>().ok().or_else(|| math_number(s)).ok_or(()) {
                Ok(n) if (1.0..=1000.0).contains(&n) && allowed.iter().any(|a| interner.name(*a).is_some_and(|x| x.parse::<u32>().is_ok())) => Value::Int(n.round() as i64),
                _ => return Err(mismatch()),
            },
        },
        (Kind::Enum(allowed), Value::Int(n)) if (1..=1000).contains(n) && allowed.iter().any(|a| interner.name(*a).is_some_and(|x| x.parse::<u32>().is_ok())) => Value::Int(*n),
        _ => return Err(mismatch()),
    })
}

#[cfg(test)]
mod math_number_tests {
    use super::*;

    #[test]
    fn math_that_gives_a_number() {
        assert_eq!(math_number("calc(88 + 1)"), Some(89.0));
        assert_eq!(math_number(" calc(2 * 3) "), Some(6.0));
        assert_eq!(math_number("5"), None, "plain text is not math");
        assert_eq!(math_number("calc(50% + 1px)"), None);
        assert_eq!(math_number("calc(2em)"), None);
        assert_eq!(whole_numbers("span calc(1 + 1)"), "span 2");
        assert_eq!(whole_numbers("n calc(1.5 + 1) m calc(1 + 1)"), "n 3 m 2");
        assert_eq!(whole_numbers("a 3"), "a 3");
    }
}
