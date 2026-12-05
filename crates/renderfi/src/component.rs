//! Markup components: a node type made in markup.
//!
//! ```html
//! <component name="card" scoped props="title image subtitle='' count:int=0" actions="visit" role="group">
//!   <style scoped> :host { padding: 12 } .title { font-weight: bold } </style>
//!   <image src="{image}"/>
//!   <text class="title">{title}</text>
//!   <text part="subtitle">{subtitle}</text>
//!   <slot/>
//!   <slot name="actions"><text>No actions</text></slot>
//!   <button on-click="@visit">Visit</button>
//! </component>
//! ```
//!
//! - **A real type.** Defining a component registers a node type (like
//!   `Context::add_type`): its props are reflected properties with kinds
//!   and defaults, `on-<action>` properties carry its actions, and other
//!   attributes of `<component>` (`role`, `focusable`, `class`...) are new
//!   defaults of the base type (`base`, `box` by default). CSS selectors,
//!   tools, accessibility and tests see `card` like any other type.
//! - **A prototype.** The template is built once, into a list of prepared
//!   nodes (types and converted properties). Making an instance copies
//!   that list (`Context::create_prepared`): nothing is parsed or checked.
//! - **Bindings.** `{prop}` in attributes and text, also inside a longer
//!   value (`src="icons/{name}.svg"`). Each binding knows the props it
//!   reads (a bit mask); a change of a prop sets only those properties.
//! - **Expressions and state.** `{open ? "a" : "b"}` reads props, state
//!   and signals (signals.rs). `state="open:bool=false"` is state that the
//!   instance owns; a prop of kind `bind` is a signal of the outside,
//!   read and written through. Both are signals named `#<node>.<name>`.
//!   `on-click={open = !open}` writes one, with no action to the app.
//! - **Slots.** The children written inside `<card>...</card>` stay the
//!   page's nodes (their styles come from the page's sheets) and are moved
//!   to the place of the `<slot>` with their `slot` name. A slot with no
//!   children shows its fallback content. There is no slot node: the
//!   children take the slot's place in its parent.
//! - **Scoped style.** Nodes of the template have `Node::host` set to the
//!   instance; `<style scoped>` sheets have the type id as their scope, and
//!   rf-markup's cascade keeps the two worlds apart (see `matches_in_scope`).
//! - **Actions.** `on-click="@visit"` inside the template sends the value
//!   of the instance's `on-visit` property, with the instance as the node.
//!
//! Instances are made by markup, by `Ui::add`, and at the next `update`
//! for nodes made any other way (transactions, the C API). Changes of
//! props from anywhere are applied at once by `Ui::set` and else at the
//! next `update`.

use crate::input::Action;
use crate::signals::Sid;
use crate::{Diagnostic, Error, NodeId, Ui, Value, atoms};
use rf_core::{Atom, Kind, PropDesc, TypeId};
use rf_markup::{Attr, AttrValue, Document, NodeKind, Pos};
use rf_util::FastMap;
use std::collections::HashMap;
use std::sync::Arc;

/// Deepest nesting of components inside components (a guard against a
/// component that uses itself through others).
const MAX_DEPTH: u32 = 32;

/// A piece of a bound value: text as written, or the value of a prop.
#[derive(Clone, Debug, PartialEq)]
enum Piece {
    Text(Box<str>),
    Prop(u8),
}

/// One node of a prototype.
struct PNode {
    ty: TypeId,
    /// `Node::alias`: the HTML name of a node made as another type.
    alias: Atom,
    /// Converted and sorted, ready for `Context::create_prepared`.
    props: Vec<(Atom, Value)>,
    children: Vec<PItem>,
    /// Data bindings (`attr={path}`) to make again for each instance.
    data: Vec<(Atom, Box<str>)>,
    /// The custom properties of the node's own style (`style="--gap: 8px"`).
    vars: Vec<(String, String)>,
}

/// A name that the template of a component can read besides signals.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Local {
    /// A prop: `props[i]`.
    Prop(u8),
    /// State of the instance: `Instance::state[i]`.
    State(u8),
    /// A prop of kind `bind`: `Instance::binds[i]`.
    Bind(u8),
}

/// A binding of the template that reads state, a bind prop, or a prop
/// inside an expression: made again for each instance, with its names.
struct PExpr {
    node: u32,
    prop: Atom,
    /// What is between the braces, or the whole text with its bindings.
    source: Box<str>,
    text: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum PItem {
    Node(u32),
    Slot(u32),
}

struct PSlot {
    /// "" for the default slot.
    name: Box<str>,
    fallback: Vec<PItem>,
}

struct PBinding {
    node: u32,
    prop: Atom,
    pieces: Box<[Piece]>,
    /// The props it reads, one bit each.
    mask: u64,
}

/// A defined component.
pub(crate) struct Def {
    name: String,
    ty: TypeId,
    /// The props in declaration order (bit `i` of a mask is `props[i]`).
    props: Vec<Atom>,
    /// Action names and their `on-<name>` properties.
    actions: Vec<(Box<str>, Atom)>,
    /// Prototype nodes, parents before children.
    nodes: Vec<PNode>,
    /// The template's top level: the children of an instance.
    roots: Vec<PItem>,
    slots: Vec<PSlot>,
    bindings: Vec<PBinding>,
    /// Bindings with expressions, state or bind props.
    exprs: Vec<PExpr>,
    /// The names of state and of bind props, and of the props.
    locals: Vec<(Box<str>, Local)>,
    /// The state: (name, the value it starts with).
    state: Vec<(Box<str>, Value)>,
    /// The props of kind `bind`.
    binds: Vec<Box<str>>,
    /// Prototype nodes that have a slot among their children.
    slot_parents: Vec<u32>,
    /// Prototype nodes that are components themselves.
    nested: Vec<u32>,
    /// The file it came from (hot reload); None for markup given in code.
    file: Option<String>,
}

/// One instance: a node of a component type with its template made.
struct Instance {
    def: Arc<Def>,
    /// The node made for each prototype node.
    nodes: Vec<NodeId>,
    /// The props as last applied to the bindings.
    values: Vec<Value>,
    /// The children given to the instance (the page's nodes), in order.
    light: Vec<NodeId>,
    /// Per slot: the light children in it.
    assigned: Vec<Vec<NodeId>>,
    /// The signals of the state, of the bind props, and of the props
    /// that expressions read (made when the first one reads it).
    state: Vec<Sid>,
    binds: Vec<Sid>,
    prop_sigs: Vec<(u8, Sid)>,
    /// The text each bound `style` set last: the next one replaces it.
    styles: Vec<(NodeId, Box<str>)>,
}

#[derive(Default)]
pub(crate) struct Components {
    defs: HashMap<TypeId, Arc<Def>>,
    instances: FastMap<NodeId, Instance>,
    /// light child -> its instance
    owner: FastMap<NodeId, NodeId>,
    /// While a prototype is built: (markup node index, node made for it).
    pub(crate) record: Option<Vec<(usize, NodeId)>>,
    /// Types named by a `<link rel="component">` whose file has not
    /// arrived: type -> file.
    waiting: HashMap<TypeId, String>,
    /// Attributes of nodes of a waiting type that the type does not have yet.
    stash: FastMap<NodeId, Vec<Attr>>,
    /// Instances being made inside instances (a guard, see MAX_DEPTH).
    depth: u32,
    /// `value={bind path}` on a component node, for its prop of kind
    /// `bind`: (node, prop name) -> the signal. Read when the instance is made.
    bind_args: FastMap<(NodeId, Atom), Sid>,
    /// The components with no node of their own, by name (open_component.rs).
    pub(crate) open: HashMap<String, Arc<crate::open_component::OpenDef>>,
    /// The top nodes built for a use of such a component: node -> the use.
    /// The content of a slot is a top node of the place of the use (None:
    /// the page).
    pub(crate) sites: FastMap<NodeId, Option<Arc<rf_markup::Site>>>,
    /// A component uses itself: templates put such uses in place when
    /// they are built (`Ui::lazy_template`), and keep the documents here.
    pub(crate) lazy: bool,
    pub(crate) lazy_docs: HashMap<(usize, usize), (Arc<Document>, Vec<usize>)>,
    /// The documents the keys of `lazy_docs` name (kept: a key is an address).
    pub(crate) lazy_keys: Vec<Arc<Document>>,
    /// Folders of `<link rel="components" href="parts/"/>`, and the tags
    /// that were looked up there and are no component.
    pub(crate) dirs: Vec<String>,
    pub(crate) not_in_dirs: std::collections::HashSet<String>,
}

impl Components {
    /// Is `ty` a component whose template is known?
    pub(crate) fn is_defined(&self, ty: TypeId) -> bool {
        cfg!(feature = "components") && !self.defs.is_empty() && self.defs.contains_key(&ty)
    }

    /// The component with no node of its own named `tag`.
    pub(crate) fn open(&self, tag: &str) -> Option<&Arc<crate::open_component::OpenDef>> {
        if !cfg!(feature = "components") || self.open.is_empty() { None } else { self.open.get(tag) }
    }

    /// Is `ty` named by a `<link rel="component">` whose file is still loading?
    pub(crate) fn is_waiting(&self, ty: TypeId) -> bool {
        !self.waiting.is_empty() && self.waiting.contains_key(&ty)
    }

    /// Keep an attribute of a node whose type is still loading.
    pub(crate) fn stash(&mut self, node: NodeId, attr: &Attr) {
        self.stash.entry(node).or_default().push(attr.clone());
    }
}

/// A prop of a `<component props="...">` list.
pub(crate) struct PropSpec {
    /// `name:bind`: a signal of the outside, not a property.
    pub bind: bool,
    pub name: String,
    /// None: a string, or the kind of the base type's property of that name.
    /// An enum is `Kind::Enum` with no atoms; its words are in `words`.
    pub kind: Option<Kind>,
    pub words: Vec<String>,
    pub default: Option<String>,
    /// `name:record` and `name:list`: the prop takes a path (a component
    /// with no node only).
    pub shape: Shape,
}

/// What a prop holds: a value, or a path whose fields or rows the
/// template reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Shape {
    Value,
    /// `user:record`: `{user.name}` reads a field.
    Record,
    /// `rows:list`: `<repeat each={rows}>`, `len(rows)`.
    List,
}

/// What `<component>` says, before anything is registered.
struct Spec {
    idx: usize,
    name: String,
    base: String,
    doc: String,
    props: Vec<PropSpec>,
    /// `state="open:bool=false"`: the same syntax as props.
    state: Vec<PropSpec>,
    actions: Vec<String>,
    defaults: Vec<(String, Value)>,
    /// Markup indices of `<slot>` elements (made boxes) and their names.
    slots: Vec<(usize, String)>,
    /// (markup index, attribute or None for text, pieces).
    bindings: Vec<(usize, Option<String>, Vec<Piece>)>,
    /// (markup index, attribute or None for text, source).
    exprs: Vec<(usize, Option<String>, String)>,
    /// Indices into `Document::stylesheets` of its `<style scoped>` blocks.
    sheets: Vec<usize>,
    /// Its `<script>` sections, checked (script.rs).
    scripts: Vec<crate::script::Pending>,
}

/// Has the `<component>` at `c` the word `scoped`: a node type with a
/// style scope of its own? Without it a component has no node of its own.
fn is_scoped(doc: &Document, c: usize) -> bool {
    matches!(&doc.nodes[c].kind, NodeKind::Element { attrs, .. } if attrs.iter().any(|a| a.name == "scoped" && !matches!(&a.value, AttrValue::String(v) if v == "false")))
}

/// The text of attribute `name` of markup node `i`.
fn attr_text(doc: &Document, i: usize, name: &str) -> Option<String> {
    let NodeKind::Element { attrs, .. } = &doc.nodes[i].kind else { return None };
    attrs.iter().find(|a| a.name == name).and_then(|a| match &a.value {
        AttrValue::String(s) => Some(s.trim().to_string()),
        _ => None,
    })
}

fn diag(pos: Pos, message: impl Into<String>) -> Diagnostic {
    Diagnostic { pos, message: message.into() }
}

pub(crate) fn valid_name(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_lowercase()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A component name: a name, or a package name and a name joined by one
/// `:` (`mylib:card`), so that the types of two packages do not collide.
pub(crate) fn valid_type_name(s: &str) -> bool {
    match s.split_once(':') {
        Some((package, name)) => valid_name(package) && valid_name(name),
        None => valid_name(s),
    }
}

/// `{name}` pieces of `s`, where `name` is one of `props`. None when `s`
/// uses no prop (then it is plain text).
fn pieces(s: &str, props: &[PropSpec]) -> Option<Vec<Piece>> {
    let mut out = Vec::new();
    let (mut text, mut any) = (String::new(), false);
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let close = after.find('}');
        let prop = close.and_then(|c| props.iter().position(|p| p.name == after[..c].trim()));
        match (close, prop) {
            (Some(c), Some(i)) => {
                text.push_str(&rest[..open]);
                if !text.is_empty() {
                    out.push(Piece::Text(std::mem::take(&mut text).into()));
                }
                out.push(Piece::Prop(i as u8));
                any = true;
                rest = &after[c + 1..];
            }
            _ => {
                text.push_str(&rest[..open + 1]);
                rest = after;
            }
        }
    }
    text.push_str(rest);
    if !text.is_empty() {
        out.push(Piece::Text(text.into()));
    }
    any.then_some(out)
}

/// Split `props="title count:int=0 label='a b'"` into specs.
pub(crate) fn parse_props(src: &str, pos: Pos, errors: &mut Vec<Diagnostic>) -> Vec<PropSpec> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote = None;
    for ch in src.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '\'' | '"') => {
                quote = Some(ch);
                cur.push('\u{0}'); // marks "a default was written", even an empty one
            }
            (None, c) if c.is_whitespace() => {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
            }
            (None, c) => cur.push(c),
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    let mut out: Vec<PropSpec> = Vec::new();
    for t in tokens {
        let (head, default) = match t.split_once('=') {
            Some((h, d)) => (h.to_string(), Some(d.replace('\u{0}', ""))),
            None => (t.replace('\u{0}', ""), None),
        };
        let (name, kind) = match head.split_once(':') {
            Some((n, k)) => (n.trim().to_string(), Some(k.trim().to_string())),
            None => (head.trim().to_string(), None),
        };
        if !valid_name(&name) {
            errors.push(diag(pos, format!("props: '{name}' is not a property name (lowercase letters, digits and '-')")));
            continue;
        }
        if out.iter().any(|p| p.name == name) {
            errors.push(diag(pos, format!("props: '{name}' is there twice")));
            continue;
        }
        let kind = match kind.as_deref() {
            None => None,
            Some("string") => Some(Kind::String),
            Some("int") => Some(Kind::Int),
            Some("float") | Some("number") => Some(Kind::Float),
            Some("bool") => Some(Kind::Bool),
            Some("color") => Some(Kind::Color),
            Some("length") => Some(Kind::Length),
            Some("edges") => Some(Kind::Edges),
            Some("bind" | "record" | "list") => None,
            Some(k) if k.starts_with("enum(") && k.ends_with(')') => Some(Kind::Enum(Vec::new())),
            Some(k) => {
                errors.push(diag(pos, format!("props: {name}: unknown kind '{k}'; use string, int, float, bool, color, length, edges, enum(a|b), bind, record or list")));
                continue;
            }
        };
        // the words become atoms when the type is registered
        let words: Vec<String> = match (&kind, head.split_once(':')) {
            (Some(Kind::Enum(_)), Some((_, k))) => k.trim()[5..k.trim().len() - 1].split('|').map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect(),
            _ => Vec::new(),
        };
        if matches!(kind, Some(Kind::Enum(_))) && words.is_empty() {
            errors.push(diag(pos, format!("props: {name}: enum() needs words, like enum(small|large)")));
            continue;
        }
        let bind = head.split_once(':').is_some_and(|(_, k)| k.trim() == "bind");
        if bind && default.is_some() {
            errors.push(diag(pos, format!("props: {name}: a bind prop has no default; it is the signal that the instance names with {name}={{bind path}}")));
            continue;
        }
        let shape = match head.split_once(':').map(|(_, k)| k.trim()) {
            Some("record") => Shape::Record,
            Some("list") => Shape::List,
            _ => Shape::Value,
        };
        if shape != Shape::Value && default.is_some() {
            errors.push(diag(pos, format!("props: {name}: a record or list prop has no default; the place that uses the component gives a path: {name}={{item}}")));
            continue;
        }
        out.push(PropSpec { bind, name, kind, default, words, shape });
    }
    if out.len() > 64 {
        errors.push(diag(pos, "a component has at most 64 props"));
        out.truncate(64);
    }
    out
}

/// A value as text, for a binding inside a longer value or a text.
fn value_text(ui: &Ui, v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.to_string(),
        other => crate::frame::fmt_value(&ui.ctx, other),
    }
}

/// The value a state starts with, from its kind and the default as written.
fn state_value(p: &PropSpec) -> Value {
    let d = p.default.as_deref();
    match &p.kind {
        Some(Kind::Bool) => Value::Bool(d == Some("true")),
        Some(Kind::Int) => Value::Int(d.and_then(|d| d.trim().parse().ok()).unwrap_or(0)),
        Some(Kind::Float) => Value::Float(d.and_then(|d| d.trim().parse().ok()).unwrap_or(0.0)),
        _ => Value::from(d.unwrap_or("")),
    }
}

impl Ui {
    // ---- defining ------------------------------------------------------------

    /// Define the components in `src` (markup with one or more
    /// `<component>` elements; other elements are ignored, `<style>`
    /// blocks outside components become a stylesheet). Each is a node type
    /// from now on. Defining a name again replaces it: instances that exist
    /// are made again from the new template, and keep their props and the
    /// children they were given. Returns the types.
    pub fn load_components(&mut self, src: &str) -> Result<Vec<TypeId>, Vec<Diagnostic>> {
        self.load_components_from(src, None)
    }

    /// Like [`Ui::load_components`], from an asset file. From a folder the
    /// file is watched: when it changes, its components are defined again
    /// and every instance is made again in place. A URL loads without
    /// blocking and returns no types; markup that names its components with
    /// `<link rel="component" href="..." name="...">` can use them at once
    /// (instances are made when the file arrives).
    pub fn load_components_file(&mut self, path: &str) -> Result<Vec<TypeId>, Vec<Diagnostic>> {
        let start = Pos { line: 1, col: 1 };
        let path = crate::assets::resolve(None, path).map_err(|e| vec![diag(start, e)])?;
        self.components_file(&path, &[], start).map_err(|e| vec![diag(start, e)])
    }

    /// The component types, in no special order.
    pub fn components(&self) -> Vec<TypeId> {
        self.components.defs.keys().copied().collect()
    }

    /// The type of the component `name`, when it is defined.
    pub fn component_type(&self, name: &str) -> Option<TypeId> {
        let ty = self.ctx.registry().find(self.ctx.lookup_atom(name)?)?;
        self.components.is_defined(ty).then_some(ty)
    }

    /// The component instance whose template made `node` (None for a node
    /// that is not inside a component).
    pub fn component_host(&self, node: NodeId) -> Option<NodeId> {
        let h = self.ctx.node(node)?.host;
        (!h.is_null()).then_some(h)
    }

    /// The node inside instance `host` that has `part="name"`.
    pub fn component_part(&self, host: NodeId, name: &str) -> Option<NodeId> {
        let inst = self.components.instances.get(&host)?;
        inst.nodes.iter().copied().find(|&n| {
            self.ctx.get_set(n, atoms::PART).and_then(Value::as_str).is_some_and(|p| p.split_ascii_whitespace().any(|x| x == name))
        })
    }

    /// The light children of instance `host` (the ones written inside it in
    /// markup, or added later), in order, wherever their slots put them.
    pub fn component_children(&self, host: NodeId) -> Vec<NodeId> {
        self.components.instances.get(&host).map(|i| i.light.clone()).unwrap_or_default()
    }

    /// Number of live component instances (tests, the inspector).
    pub fn component_instance_count(&self) -> usize {
        self.components.instances.len()
    }

    /// The file component type `ty` was defined in (None: markup given in
    /// code, or not a component). For tools that open the source.
    pub fn component_file(&self, ty: TypeId) -> Option<&str> {
        self.components.defs.get(&ty)?.file.as_deref()
    }

    pub(crate) fn load_components_from(&mut self, src: &str, file: Option<&str>) -> Result<Vec<TypeId>, Vec<Diagnostic>> {
        let in_file = |mut d: Vec<Diagnostic>| {
            if let Some(f) = file {
                d.iter_mut().for_each(|d| d.message = format!("{f}: {}", d.message));
            }
            d
        };
        let options = rf_markup::ParseOptions { values: Some(crate::custom::fits), html: self.html_preset(), bindings: self.html_bindings(), defer_flow: true, ..Default::default() };
        let mut doc = rf_markup::parse_document_with(src, options).map_err(in_file)?;
        if doc.html {
            self.use_html_preset();
        }
        if doc.bindings {
            self.set_html_bindings();
        }
        let types = self.take_components(&mut doc, file).map_err(in_file)?;
        if let Some(s) = doc.scripts.first() {
            // (the components are defined; the file as a whole is refused)
            return Err(in_file(vec![diag(s.tag_pos, "a <script> in a components file must be inside a <component>; a script outside one belongs to a document (load_markup)")]));
        }
        // plain <style> blocks of a components file are a global sheet
        if !doc.stylesheets.is_empty() {
            let slot = format!("components:{}", file.unwrap_or("code"));
            let owner = self.ctx.root().unwrap_or_default();
            self.markup_sheets(slot, std::mem::take(&mut doc.stylesheets), file, owner);
        }
        Ok(types)
    }

    /// Load the components of file `path` (resolved). `names`: the names
    /// a `<link>` promised, usable before an async file arrives.
    fn components_file(&mut self, path: &str, names: &[(String, Pos)], pos: Pos) -> Result<Vec<TypeId>, String> {
        use crate::assets::{Got, Use, Waiter};
        match self.assets.fetch(path, Waiter::Components) {
            Got::Now(b) => {
                let r = self.load_components_from(&String::from_utf8_lossy(&b), Some(path));
                if self.assets.is_sync(path) {
                    self.watch_file(path, Use::Components);
                }
                r.map_err(|d| d.iter().map(|d| format!("{}: {}", d.pos, d.message)).collect::<Vec<_>>().join("; "))
            }
            Got::Later => {
                for (name, _) in names {
                    self.placeholder_type(name, path, pos)?;
                }
                Ok(Vec::new())
            }
            Got::Err(e) => Err(e),
        }
    }

    /// A type for a component whose file has not arrived, so markup can
    /// use it now: a plain box until the file defines it.
    fn placeholder_type(&mut self, name: &str, path: &str, _pos: Pos) -> Result<(), String> {
        if let Some(ty) = self.ctx.registry().find(self.ctx.intern(name)) {
            if !self.components.is_defined(ty) && !self.components.is_waiting(ty) {
                return Err(format!("<link rel=\"component\">: '{name}' is a type already"));
            }
            if self.components.is_waiting(ty) {
                return Ok(());
            }
            return Ok(()); // defined already (a reload): keep it
        }
        let ty = self.ctx.add_type(name, "box", "A component whose file is still loading.", &[], Vec::new()).map_err(|e| format!("'{name}': {e}"))?;
        self.components.waiting.insert(ty, path.to_string());
        Ok(())
    }

    /// The file of a `<link rel="component">` or `load_components_file`
    /// arrived from an async source.
    pub(crate) fn components_arrived(&mut self, path: &str, result: Result<&[u8], &str>) {
        let r = result.map_err(str::to_string).and_then(|b| {
            self.load_components_from(&String::from_utf8_lossy(b), Some(path))
                .map_err(|d| d.iter().map(|d| format!("{}: {}", d.pos, d.message)).collect::<Vec<_>>().join("; "))
        });
        if let Err(e) = &r {
            self.assets_warn(format!("components {path}: {e}"));
        }
        // names the file was meant to define and does not
        let missing: Vec<TypeId> = self.components.waiting.iter().filter(|(_, p)| *p == path).map(|(t, _)| *t).collect();
        for ty in missing {
            self.components.waiting.remove(&ty);
            if r.is_ok() {
                let name = self.ctx.registry().get(ty).and_then(|t| self.ctx.atom_name(t.name)).unwrap_or_default();
                self.assets_warn(format!("components {path}: the file does not define '{name}'"));
            }
        }
        self.asset_event(match &r {
            Ok(_) => crate::AssetEvent::Loaded { path: path.to_string() },
            Err(e) => crate::AssetEvent::Failed { path: path.to_string(), error: e.clone() },
        });
    }

    /// A components file changed on disk: define its components again.
    pub(crate) fn reload_components_file(&mut self, path: &str) {
        let Some(text) = self.read_asset(path) else { return };
        if let Err(diags) = self.load_components_from(&String::from_utf8_lossy(&text), Some(path)) {
            for d in diags {
                self.assets_warn(format!("{path}:{}: {}", d.pos, d.message.trim_start_matches(&format!("{path}: "))));
            }
            return;
        }
        // a component with no node of its own is a part of the pages that
        // use it: the pages that came from files are built again
        if self.components.open.values().any(|d| d.file.as_deref() == Some(path)) {
            let roots: Vec<NodeId> = self.assets.markup.keys().copied().collect();
            for root in roots {
                self.reload_markup_file(root);
            }
        }
    }

    /// Take the `<component>` elements and `<link rel="component">`s out of
    /// `doc` and define them. The rest of `doc` builds as before.
    pub(crate) fn take_components(&mut self, doc: &mut Document, file: Option<&str>) -> Result<Vec<TypeId>, Vec<Diagnostic>> {
        if !cfg!(feature = "components") {
            return components_off(doc);
        }
        let mut errors = Vec::new();
        for link in std::mem::take(&mut doc.component_links) {
            let path = match crate::assets::resolve(file, &link.href) {
                Ok(p) => p,
                Err(e) => {
                    self.assets_warn(crate::assets::at(file, link.pos, format!("<link rel=\"component\">: {e}")));
                    continue;
                }
            };
            let names = [(link.component_name(), link.pos)];
            if let Err(e) = self.components_file(&path, &names, link.pos) {
                self.assets_warn(crate::assets::at(file, link.pos, format!("<link rel=\"component\">: {e}")));
            }
        }
        for (href, pos) in std::mem::take(&mut doc.component_dirs) {
            match crate::assets::resolve(file, &href) {
                Ok(p) => {
                    let dir = if p.ends_with('/') { p } else { format!("{p}/") };
                    if !self.components.dirs.contains(&dir) {
                        self.components.dirs.push(dir);
                        self.components.not_in_dirs.clear();
                    }
                }
                Err(e) => self.assets_warn(crate::assets::at(file, pos, format!("<link rel=\"components\">: {e}"))),
            }
        }
        let comps: Vec<usize> = (0..doc.nodes.len()).filter(|&i| doc.nodes[i].tag() == Some("component")).collect();
        // the components with no node of their own (open_component.rs):
        // defined first, so the rest of the document can use them
        let open: Vec<usize> = comps.iter().copied().filter(|&c| !is_scoped(doc, c)).collect();
        if doc.deferred {
            // HTML: the spaces at the edges of the elements that are real
            // elements collapse now; around a component with no node they
            // wait until its content is in its place (assets/refs.rs)
            self.look_up_tags(doc, file);
            let names: std::collections::HashSet<String> = open.iter().filter_map(|&c| attr_text(doc, c, "name")).collect();
            let components = &self.components;
            rf_markup::finish_flow(doc, &|tag| matches!(tag, "component" | "slot") || names.contains(tag) || components.open(tag).is_some());
        }
        if comps.is_empty() {
            return Ok(Vec::new());
        }
        for &c in &open {
            match doc.nodes[c].parent {
                Some(p) => doc.nodes[p].children.retain(|&x| x != c),
                None => doc.roots.retain(|&x| x != c),
            }
        }
        let mut open_defs = Vec::new();
        for &c in &open {
            if doc.nodes[c].parent.is_some_and(|p| comps.iter().any(|&o| o != c && inside(doc, p, o))) {
                errors.push(diag(doc.nodes[c].pos, "a <component> cannot be inside another <component>; put it next to it"));
                continue;
            }
            if let Some(s) = doc.scripts.iter().find(|s| s.component == Some(c)) {
                errors.push(diag(s.tag_pos, "a <script> in a component with no node of its own is not built yet; add scoped to the <component>, or handle its actions in the app"));
            }
            open_defs.extend(self.read_open(doc, c, file, &mut errors));
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        doc.scripts.retain(|s| !s.component.is_some_and(|c| open.contains(&c)));
        let changed = !open_defs.is_empty();
        for def in open_defs {
            self.components.open.insert(def.name.clone(), Arc::new(def));
        }
        if changed {
            self.components.lazy_docs.clear();
            self.components.lazy_keys.clear();
        }
        let comps: Vec<usize> = comps.into_iter().filter(|c| !open.contains(c)).collect();
        if comps.is_empty() {
            return Ok(Vec::new());
        }
        if doc.deferred {
            // (the templates of the scoped components: a block each, and
            // a slot is a part of the line, as before)
            let components = &self.components;
            rf_markup::finish_flow(doc, &|tag| components.open(tag).is_some());
        }
        // the template of a scoped component can use them
        for &c in &comps {
            self.expand_in_place(doc, c, file, &mut errors);
        }
        // out of the tree: what is left builds as if they were not there
        for &c in &comps {
            match doc.nodes[c].parent {
                Some(p) => doc.nodes[p].children.retain(|&x| x != c),
                None => doc.roots.retain(|&x| x != c),
            }
        }
        let mut specs = Vec::new();
        // the <script> sections of the components leave the document; the
        // document's own stay for the caller (script.rs)
        let (mut scripts, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut doc.scripts).into_iter().partition(|s| s.component.is_some());
        doc.scripts = rest;
        for &c in &comps {
            if doc.nodes[c].parent.is_some_and(|p| comps.iter().any(|&o| o != c && inside(doc, p, o))) {
                errors.push(diag(doc.nodes[c].pos, "a <component> cannot be inside another <component>; put it next to it"));
                continue;
            }
            if let Some(mut s) = self.read_spec(doc, c, &mut errors) {
                let (own, others): (Vec<_>, Vec<_>) = scripts.into_iter().partition(|b| b.component == Some(c));
                scripts = others;
                if !own.is_empty() {
                    match self.prepare_scripts(own, file, doc.html || self.html_preset(), None) {
                        Ok(p) => s.scripts = p,
                        Err(mut e) => errors.append(&mut e),
                    }
                }
                specs.push(s);
            }
        }
        // scoped sheets leave the document's sheets (highest index first)
        let mut scoped: Vec<(usize, rf_markup::Stylesheet)> = Vec::new();
        let mut taken: Vec<usize> = doc.scoped.iter().map(|&(s, _)| s).collect();
        rf_util::sort::sort(&mut taken);
        for &s in taken.iter().rev() {
            scoped.push((s, doc.stylesheets.remove(s)));
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        // 1. every type first, so templates can use each other
        let mut types = Vec::new();
        for s in &specs {
            match self.register_component_type(s) {
                Ok(ty) => types.push(ty),
                Err(e) => errors.push(diag(doc.nodes[s.idx].pos, e)),
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        // 2. the scripts of the components are loaded (they may register
        // the widget types the templates use), then the prototypes
        let mut started = Vec::new();
        for (s, &ty) in specs.iter_mut().zip(&types) {
            let pending = std::mem::take(&mut s.scripts);
            if !pending.is_empty() || self.scripts.has_component(ty) {
                started.push(self.start_scripts(pending, Some(ty), NodeId::default(), None));
            }
        }
        let doc = Arc::new(doc.clone());
        let mut defs = Vec::new();
        for (s, &ty) in specs.iter().zip(&types) {
            match self.build_prototype(&doc, s, ty, file) {
                Ok(d) => defs.push(d),
                Err(mut e) => errors.append(&mut e),
            }
        }
        if !errors.is_empty() {
            for st in started {
                self.scripts_failed(st);
            }
            return Err(errors);
        }
        for st in started {
            self.scripts_built(st, NodeId::default());
        }
        // 3. use them: sheets, then instances that exist
        for (s, def) in specs.iter().zip(defs) {
            let mut sheet = rf_markup::Stylesheet::default();
            for (i, part) in &scoped {
                if s.sheets.contains(i) {
                    sheet.rules.extend(part.rules.iter().cloned());
                    sheet.keyframes.extend(part.keyframes.iter().cloned());
                }
            }
            sheet.scope = def.ty.0;
            let slot = format!("component:{}", def.name);
            if sheet.rules.is_empty() && sheet.keyframes.is_empty() {
                self.remove_stylesheet(&slot);
            } else {
                self.set_sheet(&slot, Arc::new(sheet));
            }
            self.install_def(def);
        }
        Ok(types)
    }

    /// Read the attributes of `<component>` at `c`, and prepare its
    /// template in `doc` (slots become boxes, bound attributes are taken out).
    fn read_spec(&mut self, doc: &mut Document, c: usize, errors: &mut Vec<Diagnostic>) -> Option<Spec> {
        let pos = doc.nodes[c].pos;
        let NodeKind::Element { attrs, .. } = &doc.nodes[c].kind else { return None };
        let first_error = errors.len();
        let (mut name, mut base, mut doc_text, mut props, mut actions, mut defaults) = (String::new(), "box".to_string(), String::new(), Vec::new(), Vec::new(), Vec::new());
        let mut state = Vec::new();
        for a in attrs {
            let text = match &a.value {
                AttrValue::String(s) => Some(s.as_str()),
                AttrValue::Flag => None,
                AttrValue::Binding(_) => {
                    errors.push(diag(a.pos, format!("<component> {}: a binding cannot be a default", a.name)));
                    continue;
                }
            };
            match (a.name.as_str(), text) {
                ("name", Some(n)) => name = n.trim().to_string(),
                // (the kind: a node type with a style scope; see `is_scoped`)
                ("scoped", None) => {}
                ("base", Some(b)) => base = b.trim().to_string(),
                ("doc", Some(d)) => doc_text = d.to_string(),
                ("props", Some(p)) => {
                    props = parse_props(p, a.pos, errors);
                    if let Some(p) = props.iter().find(|p| p.shape != Shape::Value) {
                        errors.push(diag(a.pos, format!("props: {}: record and list props are for a component with no node of its own (a <component> without scoped); a scoped component gets values", p.name)));
                    }
                }
                ("state", Some(p)) => {
                    state = parse_props(p, a.pos, errors);
                    for s in &state {
                        if s.bind || !matches!(s.kind, None | Some(Kind::String | Kind::Int | Kind::Float | Kind::Bool)) {
                            errors.push(diag(a.pos, format!("state: {}: a state is a string, int, float or bool", s.name)));
                        }
                    }
                }
                ("actions", Some(list)) => {
                    for act in list.split_whitespace() {
                        if valid_name(act) && !actions.iter().any(|x| x == act) {
                            actions.push(act.to_string());
                        } else {
                            errors.push(diag(a.pos, format!("actions: '{act}' is not an action name (lowercase letters, digits and '-', once each)")));
                        }
                    }
                }
                ("style", Some(css)) => {
                    for decl in css.split(';').map(str::trim).filter(|d| !d.is_empty()) {
                        match decl.split_once(':') {
                            Some((k, v)) => defaults.push((k.trim().to_string(), Value::from(v.trim()))),
                            None => errors.push(diag(a.pos, format!("style: expected `name: value`, found '{decl}'"))),
                        }
                    }
                }
                (n, Some(v)) => defaults.push((n.to_string(), Value::from(v))),
                (n, None) => defaults.push((n.to_string(), Value::Bool(true))),
            }
        }
        if !valid_type_name(&name) {
            errors.push(diag(pos, format!("<component> needs name=\"...\" (lowercase letters, digits and '-'; a package name and ':' may come first, like mylib:card), found '{name}'")));
        }
        for st in &state {
            if props.iter().any(|p| p.name == st.name) {
                errors.push(diag(pos, format!("'{}' is a prop and a state; give them two names", st.name)));
            }
        }
        let mut spec = Spec { idx: c, name, base, doc: doc_text, props, state, actions, defaults, slots: Vec::new(), bindings: Vec::new(), exprs: Vec::new(), sheets: Vec::new(), scripts: Vec::new() };
        // the names an expression of the template can read besides signals
        let locals: Vec<(String, bool)> = spec.props.iter().map(|p| (p.name.clone(), p.bind)).chain(spec.state.iter().map(|s| (s.name.clone(), true))).collect();
        let is_local = |n: &str| locals.iter().any(|(l, _)| l == n.split('.').next().unwrap_or(n));
        // the props that the fast `{prop}` pieces can show
        let plain: Vec<PropSpec> = spec.props.iter().filter(|p| !p.bind).map(|p| PropSpec { bind: false, name: p.name.clone(), kind: p.kind.clone(), words: Vec::new(), default: None, shape: Shape::Value }).collect();
        let plain_index = |name: &str| plain.iter().position(|p| p.name == name);
        spec.sheets = doc.scoped.iter().filter(|&&(_, owner)| owner == c).map(|&(s, _)| s).collect();
        // the template
        let mut stack: Vec<usize> = doc.nodes[c].children.clone();
        while let Some(i) = stack.pop() {
            stack.extend(doc.nodes[i].children.iter().copied());
            let npos = doc.nodes[i].pos;
            let dynamic = std::mem::take(&mut doc.nodes[i].dynamic);
            match &mut doc.nodes[i].kind {
                NodeKind::Text(t) => {
                    if !dynamic {
                        continue;
                    }
                    // only `{prop}` pieces: the fast way, with no evaluator
                    let parts = crate::expr::split(t).unwrap_or_default();
                    let simple = parts.iter().all(|p| match p {
                        crate::expr::Part::Expr(e) => plain_index(e.trim()).is_some(),
                        crate::expr::Part::Text(_) => true,
                    });
                    if simple {
                        let p = parts
                            .iter()
                            .map(|p| match p {
                                crate::expr::Part::Expr(e) => Piece::Prop(plain_index(e.trim()).unwrap_or(0) as u8),
                                crate::expr::Part::Text(t) => Piece::Text(rf_markup::plain_text(t).into()),
                            })
                            .collect();
                        spec.bindings.push((i, None, p));
                    } else {
                        if let Err(e) = crate::expr::Expr::template(t, &parts) {
                            errors.push(diag(npos, format!("{t}: {e}")));
                        }
                        spec.exprs.push((i, None, t.clone()));
                    }
                }
                NodeKind::Element { tag, attrs } => {
                    match tag.as_str() {
                        "slot" => {
                            let slot_name = attrs.iter().find(|a| a.name == "name").and_then(|a| match &a.value {
                                AttrValue::String(s) => Some(s.trim().to_string()),
                                _ => None,
                            });
                            if attrs.iter().any(|a| a.name != "name") {
                                errors.push(diag(npos, "<slot> takes only name=\"...\""));
                            }
                            let slot_name = slot_name.unwrap_or_default();
                            if spec.slots.iter().any(|(_, n)| *n == slot_name) {
                                errors.push(diag(npos, format!("two slots named '{slot_name}'")));
                            }
                            spec.slots.push((i, slot_name));
                            *tag = "box".into();
                            attrs.clear();
                            continue;
                        }
                        "include" | "repeat" => {
                            errors.push(diag(npos, format!("<{tag}> is not supported inside a <component> template yet; pass it in a slot")));
                            continue;
                        }
                        _ => {}
                    }
                    let mut keep = Vec::with_capacity(attrs.len());
                    for a in attrs.drain(..) {
                        let bound = match &a.value {
                            AttrValue::String(s) => pieces(s, &plain),
                            AttrValue::Binding(b) => plain_index(b.trim()).map(|i| vec![Piece::Prop(i as u8)]),
                            AttrValue::Flag => None,
                        };
                        if let Some(p) = bound {
                            spec.bindings.push((i, Some(a.name.clone()), p));
                            continue;
                        }
                        let AttrValue::Binding(b) = &a.value else {
                            keep.push(a);
                            continue;
                        };
                        if a.name.starts_with("on-") && crate::expr::is_assignment(b) {
                            // a handler: `on-click={open = !open}`
                            match crate::expr::Expr::parse(b, true) {
                                Ok(e) => {
                                    let target = e.assign.as_deref().unwrap_or("");
                                    if locals.iter().any(|(l, writable)| l == target.split('.').next().unwrap_or(target) && !writable) {
                                        errors.push(diag(a.pos, format!("{}={{{b}}}: '{target}' is a prop: the instance gets it from outside. Make it a state (state=\"{target}\") or a bind prop (props=\"{target}:bind\") to write it", a.name)));
                                    }
                                }
                                Err(e) => errors.push(diag(a.pos, format!("{}={{{b}}}: {e}", a.name))),
                            }
                            keep.push(a);
                            continue;
                        }
                        // a binding that reads a prop, a state or a bind prop
                        // is made for each instance, with the instance's names
                        let text = b.trim();
                        let path = text.strip_prefix("bind").filter(|r| r.starts_with(char::is_whitespace)).map(str::trim);
                        let reads_local = match path {
                            Some(p) => is_local(p),
                            None => match crate::expr::Expr::parse(text, false) {
                                Ok(e) => e.names.iter().any(|n| is_local(n)),
                                Err(e) => {
                                    errors.push(diag(a.pos, format!("{}={{{b}}}: {e}", a.name)));
                                    false
                                }
                            },
                        };
                        if reads_local {
                            spec.exprs.push((i, Some(a.name.clone()), text.to_string()));
                        } else {
                            keep.push(a);
                        }
                    }
                    *attrs = keep;
                }
            }
        }
        rf_util::sort::sort_by_key(&mut spec.slots, |(i, _)| *i); // document order
        (errors.len() == first_error).then_some(spec)
    }

    /// Register (or register again) the node type of a component.
    fn register_component_type(&mut self, s: &Spec) -> Result<TypeId, String> {
        let name_atom = self.ctx.intern(&s.name);
        if let Some(ty) = self.ctx.registry().find(name_atom)
            && !self.components.is_defined(ty)
            && !self.components.is_waiting(ty)
        {
            return Err(format!("<component name=\"{}\" scoped>: there is a type of that name already", s.name));
        }
        let base_ty = self.ctx.registry().find(self.ctx.intern(&s.base)).ok_or_else(|| format!("<component base=\"{}\">: no such type", s.base))?;
        if self.components.is_defined(base_ty) || self.ctx.registry().find(name_atom).is_some_and(|t| self.ctx.registry().is_a(base_ty, t)) {
            return Err(format!("<component base=\"{}\">: a component cannot derive from a component", s.base));
        }
        let base = self.ctx.registry().get(base_ty).cloned().ok_or("no base type")?;
        let mut descs = Vec::new();
        let mut defaults: Vec<(String, Value)> = Vec::new();
        for p in s.props.iter().filter(|p| !p.bind) {
            let mut kind = p.kind.clone();
            if let Some(Kind::Enum(_)) = &kind {
                kind = Some(Kind::Enum(p.words.iter().map(|w| self.ctx.intern(w)).collect()));
            }
            if let Some(info) = base.property(self.ctx.intern(&p.name)) {
                // a property every node has (label, color...): the prop is that property
                if kind.as_ref().is_some_and(|k| *k != info.kind) {
                    return Err(format!("props: '{}' is a {} property of {} already", p.name, info.kind.name(), s.base));
                }
                if let Some(d) = &p.default {
                    defaults.push((p.name.clone(), Value::from(d.as_str())));
                }
                continue;
            }
            let kind = kind.unwrap_or(Kind::String);
            let default = match (&p.default, &kind) {
                (Some(d), _) => Value::from(d.as_str()),
                (None, Kind::String) => Value::from(""),
                (None, Kind::Int) => Value::Int(0),
                (None, Kind::Float) => Value::Float(0.0),
                (None, Kind::Bool) => Value::Bool(false),
                (None, Kind::Color) => Value::Color(0),
                (None, Kind::Length) => Value::Length(rf_core::Length::AUTO),
                (None, Kind::Edges) => Value::Edges([0.0; 4]),
                (None, Kind::Enum(words)) => words.first().map_or(Value::Null, |a| Value::Atom(*a)),
            };
            descs.push(PropDesc::new(&p.name, kind, default).with_category("Component").with_doc(&format!("A prop of the {} component.", s.name)));
        }
        for a in &s.actions {
            let prop = format!("on-{a}");
            if base.property(self.ctx.intern(&prop)).is_none() {
                descs.push(PropDesc::new(&prop, Kind::String, "").with_category("Events").with_doc(&format!("Action name sent when the {} component sends '{a}'.", s.name)));
            }
        }
        defaults.extend(s.defaults.iter().cloned());
        let refs: Vec<(&str, Value)> = defaults.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let doc = if s.doc.is_empty() { format!("The {} component (markup).", s.name) } else { s.doc.clone() };
        let events = s.actions.iter().map(|a| rf_core::EventDesc { name: a.clone(), handler: format!("on-{a}"), payload: None, doc: format!("Sent by the {} component.", s.name) }).collect();
        let ty = self.ctx.add_type_with_events(&s.name, &s.base, &doc, &refs, descs, events).map_err(|e| match e {
            Error::UnknownProperty { name, nearest, .. } => format!(
                "<component name=\"{}\" scoped>: the attribute '{name}' is not a property of {}{} (attributes other than name, base, doc, props and actions are defaults of the base type's properties)",
                s.name,
                s.base,
                nearest.map(|n| format!("; did you mean '{n}'?")).unwrap_or_default()
            ),
            e => format!("<component name=\"{}\" scoped>: {e}", s.name),
        })?;
        self.ctx.set_component_type(ty, true);
        self.native.get_mut().types_changed();
        Ok(ty)
    }

    /// Build the template of `s` once and keep it as prepared nodes.
    fn build_prototype(&mut self, doc: &Arc<Document>, s: &Spec, ty: TypeId, file: Option<&str>) -> Result<Def, Vec<Diagnostic>> {
        let temp = self.ctx.create(atoms::BOX).map_err(|e| vec![diag(doc.nodes[s.idx].pos, e.to_string())])?;
        let (mut errors, mut created) = (Vec::new(), Vec::new());
        let saved = self.components.record.replace(Vec::new());
        self.build_children(doc, s.idx, temp, &mut errors, &mut created);
        let record = std::mem::replace(&mut self.components.record, saved).unwrap_or_default();
        let result = if errors.is_empty() { self.snapshot(s, ty, temp, &record, file) } else { Err(errors) };
        let _ = self.ctx.destroy(temp);
        for n in created {
            let _ = self.ctx.destroy(n); // (nodes not under temp, if any)
        }
        result.map_err(|mut e| {
            if let Some(f) = doc.file_of(s.idx) {
                e.iter_mut().for_each(|d| d.message = format!("{f}: {}", d.message));
            }
            e
        })
    }

    /// Turn the built template under `temp` into a prototype.
    fn snapshot(&mut self, s: &Spec, ty: TypeId, temp: NodeId, record: &[(usize, NodeId)], file: Option<&str>) -> Result<Def, Vec<Diagnostic>> {
        let node_of = |doc_idx: usize| record.iter().find(|(d, _)| *d == doc_idx).map(|(_, n)| *n);
        let slot_of: HashMap<NodeId, u32> = s.slots.iter().enumerate().filter_map(|(k, (d, _))| node_of(*d).map(|n| (n, k as u32))).collect();
        let mut def = Def {
            name: s.name.clone(),
            ty,
            props: s.props.iter().filter(|p| !p.bind).map(|p| self.ctx.intern(&p.name)).collect(),
            actions: s.actions.iter().map(|a| (a.as_str().into(), self.ctx.intern(&format!("on-{a}")))).collect(),
            nodes: Vec::new(),
            roots: Vec::new(),
            slots: s.slots.iter().map(|(_, n)| PSlot { name: n.as_str().into(), fallback: Vec::new() }).collect(),
            bindings: Vec::new(),
            exprs: Vec::new(),
            locals: Vec::new(),
            state: s.state.iter().map(|p| (p.name.as_str().into(), state_value(p))).collect(),
            binds: s.props.iter().filter(|p| p.bind).map(|p| p.name.as_str().into()).collect(),
            slot_parents: Vec::new(),
            nested: Vec::new(),
            file: file.map(str::to_string),
        };
        // data bindings of the template's nodes, to make again per instance
        let mut index: HashMap<NodeId, u32> = HashMap::new();
        let top = self.ctx.node(temp).map(|n| n.children.clone()).unwrap_or_default();
        let mut roots = Vec::new();
        for n in top {
            roots.push(self.snap_node(&mut def, n, &slot_of, &mut index));
        }
        def.roots = roots;
        let data = self.data_bindings_of(&index);
        for (n, prop, path) in data {
            def.nodes[index[&n] as usize].data.push((prop, path.into()));
        }
        for (d, attr, p) in &s.bindings {
            let Some(n) = node_of(*d) else { continue };
            let Some(&pn) = index.get(&n) else { continue };
            let prop = match attr {
                Some(a) => self.ctx.intern(a),
                None => atoms::TEXT,
            };
            let free = attr.as_deref().is_some_and(|a| a == "style" || a.starts_with("--"));
            if !free && self.ctx.type_info(n).and_then(|t| t.property(prop)).is_none() {
                let tag = self.ctx.type_info(n).and_then(|t| self.ctx.atom_name(t.name)).unwrap_or_default();
                return Err(vec![diag(Pos::default(), format!("<component name=\"{}\" scoped>: <{tag}> has no attribute '{}'", s.name, attr.as_deref().unwrap_or("text")))]);
            }
            let mask = p.iter().fold(0u64, |m, x| if let Piece::Prop(i) = x { m | 1 << i } else { m });
            def.bindings.push(PBinding { node: pn, prop, pieces: p.clone().into(), mask });
        }
        for (k, p) in s.props.iter().filter(|p| !p.bind).enumerate() {
            def.locals.push((p.name.as_str().into(), Local::Prop(k as u8)));
        }
        for (k, p) in s.state.iter().enumerate() {
            def.locals.push((p.name.as_str().into(), Local::State(k as u8)));
        }
        for (k, p) in s.props.iter().filter(|p| p.bind).enumerate() {
            def.locals.push((p.name.as_str().into(), Local::Bind(k as u8)));
        }
        for (d, attr, source) in &s.exprs {
            let Some(n) = node_of(*d) else { continue };
            let Some(&pn) = index.get(&n) else { continue };
            let prop = match attr {
                Some(a) => self.ctx.intern(a),
                None => atoms::TEXT,
            };
            let nested_bind = attr.is_some() && source.starts_with("bind") && self.ctx.node(n).is_some_and(|x| self.components.defs.get(&x.ty).is_some_and(|d| d.binds.iter().any(|b| Some(&**b) == attr.as_deref())));
            let free = attr.as_deref().is_some_and(|a| a == "style" || a.starts_with("--"));
            if !nested_bind && !free && self.ctx.type_info(n).and_then(|t| t.property(prop)).is_none() {
                let tag = self.ctx.type_info(n).and_then(|t| self.ctx.atom_name(t.name)).unwrap_or_default();
                return Err(vec![diag(Pos::default(), format!("<component name=\"{}\" scoped>: <{tag}> has no attribute '{}'", s.name, attr.as_deref().unwrap_or("text")))]);
            }
            def.exprs.push(PExpr { node: pn, prop, source: source.as_str().into(), text: attr.is_none() });
        }
        for (i, pn) in def.nodes.iter().enumerate() {
            if pn.children.iter().any(|c| matches!(c, PItem::Slot(_))) {
                def.slot_parents.push(i as u32);
            }
            if pn.ty == ty {
                return Err(vec![diag(Pos::default(), format!("<component name=\"{}\" scoped> uses itself", s.name))]);
            }
            if self.components.is_defined(pn.ty) || self.components.is_waiting(pn.ty) {
                def.nested.push(i as u32);
            }
        }
        Ok(def)
    }

    fn snap_node(&self, def: &mut Def, n: NodeId, slot_of: &HashMap<NodeId, u32>, index: &mut HashMap<NodeId, u32>) -> PItem {
        let node = self.ctx.node(n).expect("a node just built");
        let children = node.children.clone();
        if let Some(&k) = slot_of.get(&n) {
            let fallback = children.iter().map(|&c| self.snap_node(def, c, slot_of, index)).collect();
            def.slots[k as usize].fallback = fallback;
            return PItem::Slot(k);
        }
        let i = def.nodes.len() as u32;
        index.insert(n, i);
        def.nodes.push(PNode { ty: node.ty, alias: node.alias, props: node.props.clone(), children: Vec::new(), data: Vec::new(), vars: self.frame.own_vars(n) });
        let items = children.iter().map(|&c| self.snap_node(def, c, slot_of, index)).collect();
        def.nodes[i as usize].children = items;
        PItem::Node(i)
    }

    /// Use a new definition: instances of an older one are made again.
    fn install_def(&mut self, def: Def) {
        let def = Arc::new(def);
        let ty = def.ty;
        self.components.waiting.remove(&ty);
        self.components.defs.insert(ty, def);
        // existing instances (hot reload), then nodes made before the type was known
        let old: Vec<NodeId> = self.components.instances.iter().filter(|(_, i)| i.def.ty == ty).map(|(n, _)| *n).collect();
        for host in old {
            self.remake_instance(host);
        }
        let bare: Vec<NodeId> = self.ctx.tree().iter().filter(|n| n.ty == ty && !self.components.instances.contains_key(&n.id)).map(|n| n.id).collect();
        for host in bare {
            self.unstash(host);
            self.component_attach(host);
        }
    }

    /// Apply the attributes a node of a waiting type could not take.
    fn unstash(&mut self, node: NodeId) {
        let Some(attrs) = self.components.stash.remove(&node) else { return };
        for a in attrs {
            if let Err(e) = self.apply_attr(node, &a) {
                let msg = self.explain_attr_error(&a.name, &e);
                self.assets_warn(format!("{}: {msg}", a.pos));
            }
        }
    }

    // ---- instances -----------------------------------------------------------

    /// Make the template of the component node `host`. Its children so
    /// far are the light children (they go to the slots).
    pub(crate) fn component_attach(&mut self, host: NodeId) {
        let Some(ty) = self.ctx.node(host).map(|n| n.ty) else { return };
        let Some(def) = self.components.defs.get(&ty).cloned() else { return };
        if self.components.record.is_some() || self.components.instances.contains_key(&host) {
            return; // a prototype is being built, or done already
        }
        if self.components.depth >= MAX_DEPTH {
            self.frame.warn(format!("component '{}': components nested more than {MAX_DEPTH} deep (does it use itself?)", def.name));
            return;
        }
        rf_trace::zone!("load.instance");
        self.components.depth += 1;
        let light = self.ctx.node(host).map(|n| n.children.clone()).unwrap_or_default();
        for &c in &light {
            let _ = self.ctx.detach(c);
        }
        // copy the prototype
        let mut nodes = Vec::with_capacity(def.nodes.len());
        for p in &def.nodes {
            match self.ctx.create_prepared(p.ty, p.props.clone(), host) {
                Ok(n) => {
                    if !p.alias.is_none() {
                        let _ = self.ctx.set_alias(n, p.alias);
                    }
                    nodes.push(n)
                }
                Err(_) => nodes.push(NodeId::NULL),
            }
        }
        for (i, p) in def.nodes.iter().enumerate() {
            for item in &p.children {
                if let PItem::Node(c) = item {
                    let _ = self.ctx.append_child(nodes[i], nodes[*c as usize]);
                }
            }
            for (prop, path) in &p.data {
                let name = self.ctx.atom_name(*prop).unwrap_or_default();
                let _ = self.bind(nodes[i], &name, path);
            }
            for (name, value) in &p.vars {
                let _ = self.set_css_var(nodes[i], name, Some(value));
            }
        }
        for &c in &light {
            self.components.owner.insert(c, host);
        }
        let values = def.props.iter().map(|&a| self.ctx.get(host, a).unwrap_or(Value::Null)).collect();
        // state and bind props are signals of the instance
        let mut state = Vec::with_capacity(def.state.len());
        for (name, start) in &def.state {
            let s = self.signals.intern(&format!("#{:x}.{name}", host.0));
            self.signals.write(s, start.clone());
            state.push(s);
        }
        let mut binds = Vec::with_capacity(def.binds.len());
        for name in &def.binds {
            let arg = self.components.bind_args.remove(&(host, self.ctx.intern(name)));
            // (not bound from outside: a signal of its own, so the component works alone)
            binds.push(arg.unwrap_or_else(|| self.signals.intern(&format!("#{:x}.{name}", host.0))));
        }
        let inst = Instance { def: def.clone(), nodes, values, light, assigned: vec![Vec::new(); def.slots.len()], state, binds, prop_sigs: Vec::new(), styles: Vec::new() };
        self.components.instances.insert(host, inst);
        self.distribute(host);
        self.apply_bindings(host, u64::MAX);
        for e in &def.exprs {
            let node = self.components.instances[&host].nodes[e.node as usize];
            let name = self.ctx.atom_name(e.prop).unwrap_or_default();
            let r = if e.text { self.bind_text(node, &e.source, Some(host)) } else { self.bind_scoped(node, &name, &e.source, Some(host)).map_err(|err| err.to_string()) };
            if let Err(why) = r {
                self.frame.warn(format!("component '{}': {name}={{{}}}: {why}", def.name, e.source));
            }
        }
        let nested: Vec<NodeId> = def.nested.iter().map(|&i| self.components.instances[&host].nodes[i as usize]).collect();
        for n in nested {
            self.component_attach(n);
        }
        self.components.depth -= 1;
    }

    /// Put the light children of `host` in their slots, and every slot's
    /// content (or fallback) in its place.
    fn distribute(&mut self, host: NodeId) {
        let Some(inst) = self.components.instances.get_mut(&host) else { return };
        let def = inst.def.clone();
        let ctx = &self.ctx;
        inst.light.retain(|&c| ctx.node(c).is_some());
        for a in inst.assigned.iter_mut() {
            a.clear();
        }
        for &c in &inst.light {
            let name = ctx.get_set(c, atoms::SLOT).and_then(Value::as_str).unwrap_or("");
            if let Some(k) = def.slots.iter().position(|s| &*s.name == name) {
                inst.assigned[k].push(c);
            }
        }
        // the places: the instance, and template nodes with slots
        let mut places = vec![(host, self.expand(&def.roots, host))];
        for &p in &def.slot_parents {
            let parent = self.components.instances[&host].nodes[p as usize];
            places.push((parent, self.expand(&def.nodes[p as usize].children, host)));
        }
        // light children in no slot are not shown
        let unshown: Vec<NodeId> = {
            let inst = &self.components.instances[&host];
            inst.light.iter().copied().filter(|c| !inst.assigned.iter().any(|a| a.contains(c))).collect()
        };
        for c in unshown {
            let _ = self.ctx.detach(c);
        }
        for (parent, want) in places {
            self.place_children(parent, &want);
        }
    }

    /// The nodes `items` stand for in instance `host`.
    fn expand(&self, items: &[PItem], host: NodeId) -> Vec<NodeId> {
        let inst = &self.components.instances[&host];
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            match *item {
                PItem::Node(i) => out.push(inst.nodes[i as usize]),
                PItem::Slot(k) if inst.assigned[k as usize].is_empty() => out.extend(self.expand(&inst.def.slots[k as usize].fallback, host)),
                PItem::Slot(k) => out.extend(&inst.assigned[k as usize]),
            }
        }
        out
    }

    /// Make the children of `parent` exactly `want`, moving as little as possible.
    fn place_children(&mut self, parent: NodeId, want: &[NodeId]) {
        let have = self.ctx.node(parent).map(|n| n.children.clone()).unwrap_or_default();
        if have == want {
            return;
        }
        for c in have {
            if !want.contains(&c) {
                let _ = self.ctx.detach(c);
            }
        }
        for (i, &n) in want.iter().enumerate() {
            if self.ctx.node(parent).and_then(|p| p.children.get(i)) != Some(&n) {
                let _ = self.ctx.insert_child(parent, i, n);
            }
        }
    }

    /// Set the bound properties of instance `host` that read a prop in `mask`.
    fn apply_bindings(&mut self, host: NodeId, mask: u64) {
        let Some(inst) = self.components.instances.get(&host) else { return };
        let def = inst.def.clone();
        let mut sets = Vec::new();
        for b in def.bindings.iter().filter(|b| b.mask & mask != 0) {
            let node = inst.nodes[b.node as usize];
            let value = match &*b.pieces {
                [Piece::Prop(i)] => inst.values[*i as usize].clone(),
                pieces => {
                    let mut s = String::new();
                    for p in pieces {
                        match p {
                            Piece::Text(t) => s.push_str(t),
                            Piece::Prop(i) => s.push_str(&value_text(self, &inst.values[*i as usize])),
                        }
                    }
                    Value::from(s)
                }
            };
            sets.push((node, b.prop, value));
        }
        for (node, prop, value) in sets {
            self.set_bound(host, node, prop, value);
        }
    }

    /// Set a bound property; a value of another kind is tried as text
    /// (an int prop shown in a text).
    fn set_bound(&mut self, host: NodeId, node: NodeId, prop: Atom, value: Value) {
        // `--gap="{gap}px"` and `style="--gap: {gap}px"` in a template
        let name = self.ctx.atom_name(prop).unwrap_or_default();
        if name.starts_with("--") || &*name == "style" {
            let text = value_text(self, &value);
            let r = if &*name == "style" {
                // (the new text replaces the one set before)
                let old = self.components.instances.get_mut(&host).and_then(|inst| match inst.styles.iter_mut().find(|(n, _)| *n == node) {
                    Some((_, t)) => Some(std::mem::replace(t, text.as_str().into())),
                    None => {
                        inst.styles.push((node, text.as_str().into()));
                        None
                    }
                });
                self.replace_bound_style(node, old.as_deref(), &text)
            } else {
                self.set_css_var(node, &name, Some(&text))
            };
            if let Err(e) = r {
                self.frame.warn(format!("component binding {name}: {e}"));
            }
            return;
        }
        let r = match self.ctx.set(node, prop, value.clone()) {
            Err(Error::TypeMismatch { .. }) if value.as_str().is_none() => {
                let text = value_text(self, &value);
                self.ctx.set(node, prop, text)
            }
            r => r,
        };
        if let Err(e) = r {
            let name = self.ctx.atom_name(prop).unwrap_or_default();
            self.frame.warn(format!("component binding {name}: {e}"));
        }
        if self.components.instances.contains_key(&node) {
            self.sync_component(node);
        }
    }

    /// Show the props of instance `host` in its bound nodes, and put new
    /// children of it in their slots. Cheap when nothing changed.
    pub(crate) fn sync_component(&mut self, host: NodeId) {
        let Some(inst) = self.components.instances.get_mut(&host) else { return };
        let def = inst.def.clone();
        let mut mask = 0u64;
        for (i, &a) in def.props.iter().enumerate() {
            let v = self.ctx.get(host, a).unwrap_or(Value::Null);
            if inst.values[i] != v {
                inst.values[i] = v;
                mask |= 1 << i;
            }
        }
        if mask != 0 {
            // the props that expressions read are signals: write the new values
            let writes: Vec<(Sid, Value)> = inst.prop_sigs.iter().filter(|(i, _)| mask & (1 << i) != 0).map(|&(i, s)| (s, inst.values[i as usize].clone())).collect();
            for (s, v) in writes {
                let v = self.plain_value(v);
                self.signals.write(s, v);
            }
            self.apply_bindings(host, mask);
        }
        // children added to the instance in code are light children
        let want = self.expand(&def.roots, host);
        let have = self.ctx.node(host).map(|n| n.children.clone()).unwrap_or_default();
        if have != want {
            let inst = self.components.instances.get_mut(&host).expect("an instance");
            for c in have {
                if !want.contains(&c) && !inst.nodes.contains(&c) && !inst.light.contains(&c) {
                    inst.light.push(c);
                    self.components.owner.insert(c, host);
                }
            }
            self.distribute(host);
        }
    }

    /// At the start of `update`: make the templates of new component
    /// nodes, show changed props, refill slots whose children went away,
    /// forget instances that were destroyed. No cost without components.
    pub(crate) fn sync_components(&mut self) {
        if !cfg!(feature = "components") || self.components.defs.is_empty() {
            return;
        }
        rf_trace::zone!("ui.components");
        let tree = self.ctx.tree();
        let reg = self.ctx.registry();
        let mut hosts = Vec::new();
        let mut fresh = Vec::new();
        for &n in tree.changed() {
            let Some(node) = tree.get(n) else { continue };
            if self.components.instances.contains_key(&n) {
                hosts.push(n);
            } else if reg.get(node.ty).is_some_and(|t| t.component) && self.components.defs.contains_key(&node.ty) {
                fresh.push(n);
            }
        }
        let mut gone = Vec::new();
        let mut refill = Vec::new();
        for &d in tree.detached() {
            if self.components.instances.contains_key(&d) && !tree.contains(d) {
                gone.push(d);
            } else if let Some(&host) = self.components.owner.get(&d) {
                refill.push(host);
            }
        }
        for host in gone {
            self.drop_instance(host);
        }
        for n in fresh {
            self.component_attach(n);
        }
        rf_util::sort::sort(&mut refill);
        refill.dedup();
        for host in refill {
            self.refill(host);
        }
        for host in hosts {
            self.sync_component(host);
        }
    }

    /// Light children of `host` may have been destroyed or moved away by
    /// the app: forget them, and show fallbacks where slots are empty now.
    fn refill(&mut self, host: NodeId) {
        let Some(inst) = self.components.instances.get(&host) else { return };
        let ctx = &self.ctx;
        let ours = |p: NodeId| p == host || ctx.node(p).is_some_and(|n| n.host == host);
        let mut lost = Vec::new();
        for &c in &inst.light {
            let shown = inst.assigned.iter().any(|a| a.contains(&c));
            let keep = match ctx.node(c) {
                None => false,
                Some(n) => match n.parent {
                    Some(p) => ours(p),
                    None => !shown, // in no slot: hidden by us, still the instance's
                },
            };
            if !keep {
                lost.push(c);
            }
        }
        if lost.is_empty() {
            return;
        }
        let inst = self.components.instances.get_mut(&host).expect("an instance");
        inst.light.retain(|c| !lost.contains(c));
        for c in lost {
            self.components.owner.remove(&c);
        }
        self.distribute(host);
    }

    /// Forget a destroyed instance; destroy what only it kept alive
    /// (hidden fallbacks, light children in no slot).
    fn drop_instance(&mut self, host: NodeId) {
        let Some(inst) = self.components.instances.remove(&host) else { return };
        self.drop_locals(host, &inst);
        for &c in &inst.light {
            self.components.owner.remove(&c);
            if self.ctx.node(c).is_some_and(|n| n.parent.is_none()) {
                let _ = self.ctx.destroy(c);
            }
        }
        for &n in &inst.nodes {
            if self.ctx.node(n).is_some_and(|x| x.parent.is_none()) {
                let _ = self.ctx.destroy(n);
            }
        }
    }

    /// Make an instance again from its (new) definition, keeping its props
    /// and its light children (hot reload).
    fn remake_instance(&mut self, host: NodeId) {
        let Some(inst) = self.components.instances.remove(&host) else { return };
        // (the state starts again: the new template may have another state)
        self.drop_locals(host, &inst);
        let light: Vec<NodeId> = inst.light.iter().copied().filter(|&c| self.ctx.node(c).is_some()).collect();
        for &c in &light {
            let _ = self.ctx.detach(c);
        }
        for &n in &inst.nodes {
            if self.ctx.node(n).is_some() {
                let _ = self.ctx.destroy(n);
            }
        }
        for c in self.ctx.node(host).map(|n| n.children.clone()).unwrap_or_default() {
            let _ = self.ctx.destroy(c); // (a stray node: nothing else should be left)
        }
        for &c in &light {
            let _ = self.ctx.append_child(host, c);
        }
        self.component_attach(host);
    }

    /// Forget the signals of an instance that went away (`#<node>.<name>`).
    fn drop_locals(&mut self, host: NodeId, inst: &Instance) {
        let prefix = format!("#{:x}.", host.0);
        for &s in inst.state.iter().chain(&inst.binds).chain(inst.prop_sigs.iter().map(|(_, s)| s)) {
            if self.signals.sig(s).path.starts_with(&prefix) {
                self.drop_sid(s);
            }
        }
    }

    /// A value for a signal: an enum word is its text.
    pub(crate) fn plain_value(&self, v: Value) -> Value {
        match v {
            Value::Atom(a) => Value::from(&*self.ctx.atom_name(a).unwrap_or_default()),
            v => v,
        }
    }

    /// The signal that `name` stands for inside the template of
    /// instance `host`: a prop, a state or a bind prop of it (also with a
    /// longer path after a bind prop or a state). The flag: it can be
    /// written (a prop cannot). None: not a name of the instance.
    pub(crate) fn component_local(&mut self, host: NodeId, name: &str) -> Option<(Sid, bool)> {
        if !cfg!(feature = "components") {
            return None;
        }
        let inst = self.components.instances.get(&host)?;
        let (first, rest) = name.split_once('.').map_or((name, None), |(a, b)| (a, Some(b)));
        let local = inst.def.locals.iter().find(|(n, _)| &**n == first)?.1;
        let (base, writable) = match local {
            Local::State(i) => (inst.state[i as usize], true),
            Local::Bind(i) => (inst.binds[i as usize], true),
            Local::Prop(i) => match inst.prop_sigs.iter().find(|p| p.0 == i) {
                Some(&(_, s)) => (s, false),
                None => {
                    let value = inst.values[i as usize].clone();
                    let s = self.signals.intern(&format!("#{:x}.{first}", host.0));
                    let value = self.plain_value(value);
                    self.signals.write(s, value);
                    self.components.instances.get_mut(&host)?.prop_sigs.push((i, s));
                    (s, false)
                }
            },
        };
        match rest {
            // (`user.name` where `user` is a bind prop: the field of the record)
            Some(rest) => {
                let path = format!("{}.{rest}", self.signals.sig(base).path);
                Some((self.signals.intern(&path), writable))
            }
            None => Some((base, writable)),
        }
    }

    /// `prop={bind path}` on the component node `node`, when `prop` is a
    /// prop of kind `bind` of its type: remember the signal for the
    /// instance. False: the type has no such bind prop.
    pub(crate) fn component_bind_arg(&mut self, node: NodeId, prop: Atom, s: Sid) -> bool {
        let Some(ty) = self.ctx.node(node).map(|n| n.ty) else { return false };
        let Some(def) = self.components.defs.get(&ty) else { return false };
        let name = self.ctx.atom_name(prop).unwrap_or_default();
        let Some(k) = def.binds.iter().position(|b| **b == *name) else { return false };
        match self.components.instances.get_mut(&node) {
            Some(inst) => inst.binds[k] = s, // (bound again later: new readers use it)
            None => {
                self.components.bind_args.insert((node, prop), s);
            }
        }
        true
    }

    /// Is `prop` a prop of kind `bind` of the component type of `node`?
    pub(crate) fn is_bind_prop(&self, node: NodeId, prop: &str) -> bool {
        self.ctx.node(node).and_then(|n| self.components.defs.get(&n.ty)).is_some_and(|d| d.binds.iter().any(|b| &**b == prop))
    }

    /// The value of the state `name` of the component instance `host`.
    pub fn state(&self, host: NodeId, name: &str) -> Option<&Value> {
        let inst = self.components.instances.get(&host)?;
        let i = inst.def.state.iter().position(|(n, _)| &**n == name)?;
        Some(self.signals.value(inst.state[i]))
    }

    /// Set the state `name` of the component instance `host`. False: the
    /// instance has no such state.
    pub fn set_state(&mut self, host: NodeId, name: &str, value: impl Into<Value>) -> bool {
        let Some(inst) = self.components.instances.get(&host) else { return false };
        let Some(i) = inst.def.state.iter().position(|(n, _)| &**n == name) else { return false };
        let s = inst.state[i];
        self.signals.write(s, value.into());
        true
    }

    /// Actions named `@name` come from inside a component: they leave the
    /// instance as the value of its `on-name` property, with the instance as
    /// the node. One without a value is dropped.
    pub(crate) fn route_component_actions(&self, actions: &mut Vec<Action>) {
        if !cfg!(feature = "components") || self.components.defs.is_empty() || !actions.iter().any(|a| a.name.starts_with('@')) {
            return;
        }
        actions.retain_mut(|a| {
            while let Some(name) = a.name.strip_prefix('@') {
                let Some(host) = self.component_host(a.node) else { return true };
                // a node of a sandboxed document: only a component inside
                // the same document takes its `@name`. The container (the
                // style host of the document's nodes) can be a component
                // of the app; its actions are not the document's to send.
                // The name stays as it is, and the document's filter drops it.
                if self.sandbox.active()
                    && let Some(doc) = self.document_of(a.node)
                    && self.document_of(host) != Some(doc)
                {
                    return true;
                }
                let Some(inst) = self.components.instances.get(&host) else { return false };
                let Some(&(_, prop)) = inst.def.actions.iter().find(|(n, _)| &**n == name) else {
                    return false;
                };
                match self.ctx.get(host, prop).ok().as_ref().and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    Some(v) => {
                        a.name = v.into();
                        a.node = host;
                    }
                    None => return false,
                }
            }
            true
        });
    }

    /// Change the children of a component instance in code: `child` is a
    /// light child (it goes to its slot). False when `parent` is no instance.
    pub(crate) fn component_insert(&mut self, parent: NodeId, index: usize, child: NodeId) -> bool {
        if !cfg!(feature = "components") {
            return false;
        }
        let Some(inst) = self.components.instances.get_mut(&parent) else { return false };
        inst.light.retain(|&c| c != child);
        let at = index.min(inst.light.len());
        inst.light.insert(at, child);
        self.components.owner.insert(child, parent);
        let _ = self.ctx.detach(child);
        self.distribute(parent);
        true
    }
}

/// Is markup node `i` at or below node `ancestor`?
fn inside(doc: &Document, mut i: usize, ancestor: usize) -> bool {
    loop {
        if i == ancestor {
            return true;
        }
        match doc.nodes[i].parent {
            Some(p) => i = p,
            None => return false,
        }
    }
}

/// Without the `components` feature: a document with `<component>`
/// elements or `<link rel="component">` gets an error that names the
/// feature; one without them loads as usual.
fn components_off(doc: &mut Document) -> Result<Vec<TypeId>, Vec<Diagnostic>> {
    let note = "needs the renderfi feature 'components', which this build leaves out";
    let links = std::mem::take(&mut doc.component_links).into_iter().map(|l| Diagnostic { pos: l.pos, message: format!("<link rel=\"component\">: {note}") });
    let elements = doc.nodes.iter().filter(|n| n.tag() == Some("component")).map(|n| Diagnostic { pos: n.pos, message: format!("<component>: {note}") });
    let errors: Vec<Diagnostic> = links.chain(elements).collect();
    if errors.is_empty() { Ok(Vec::new()) } else { Err(errors) }
}
