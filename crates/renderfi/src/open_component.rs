//! Components with no node of their own: `<component>` without `scoped`.
//!
//! ```html
//! <component name="avatar" props="src='' initial='' size:int=40" actions="pick">
//!   <div class="avatar" style={"width: " + size + "px"} on-click="@pick">
//!     <show when={src == ""}><span class="avatar-initials">{initial}</span></show>
//!     <slot/>
//!   </div>
//! </component>
//!
//! <repeat each={people}><avatar initial={item.initial} size={40}/></repeat>
//! ```
//!
//! Such a component is like a function component of React: a use of it
//! makes no node. The nodes of its template take the place of the use,
//! so the tree is the tree of the markup written out, and the page's CSS
//! and every selector see it as that.
//!
//! How: when a document is put together (assets/refs.rs, where includes
//! are put in place too), each use is replaced by a copy of the
//! template. The copy is made with the names of the use:
//!
//! - **Props** are the caller's expressions. A name of a prop in an
//!   expression of the template is replaced by what the caller wrote: a
//!   constant, a path, or an expression in brackets. An expression that
//!   has only constants left is computed now and becomes a plain
//!   attribute or plain text, so it costs nothing later.
//! - **Rows.** The template does not see the `item` of the caller. The
//!   caller's expressions keep their own rows also inside a `<repeat>` of
//!   the template: `item$1` is the row of the repeat one further out
//!   (`DataStore::scoped`).
//! - **Slots.** The children of the use take the place of `<slot/>`, with
//!   the names of the caller.
//! - **Actions.** `on-click="@pick"` becomes what the caller wrote for
//!   `on-pick`: a name, an expression, or a handler.
//! - **Attributes** of the use that are no props go to the root element
//!   of the template: `class` is added, `style` is put last, others are set.
//!
//! What marks an instance: every copied node knows its use ([`Site`]),
//! and the top nodes built from it are noted (`Components::sites`), for
//! warnings and tools. No node, no style and no work per frame.

use crate::component::{PropSpec, Shape};
use crate::expr::{self, Expr};
use crate::{Diagnostic, Value};
use rf_core::Kind;
use rf_markup::{Attr, AttrValue, Document, NodeKind, Pos};
use std::collections::HashMap;
use std::sync::Arc;

/// A component with no node of its own.
pub(crate) struct OpenDef {
    pub name: String,
    pub props: Vec<PropSpec>,
    pub actions: Vec<String>,
    /// The template alone, as a document of its own.
    pub doc: Arc<Document>,
    /// The element that takes the attributes of a use that are no props:
    /// the one marked `root`, else the only element at the top.
    pub root: Option<usize>,
    /// The names of its slots ("" is the default slot).
    pub slots: Vec<String>,
    pub file: Option<String>,
    /// `doc="..."`: what it is, for tools.
    pub doc_text: String,
}

/// What the caller gave for a prop.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Arg {
    /// A value, written as the expression language writes it (`40`, `"a"`, `true`).
    Const(String),
    /// A path of a signal (the rows of the caller in the absolute form).
    Path(String),
    /// Another expression (rows in the absolute form).
    Expr(String),
}

/// What the caller gave for an action: the value of its `on-<action>`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Act {
    /// `on-pick="page.pick"`.
    Name(String),
    /// `on-pick={"page.pick:" + item.id}` or `on-pick={open = false}`
    /// (rows in the absolute form).
    Bound(String),
}

/// One use of a component, while its template is copied.
pub(crate) struct Env<'a> {
    pub def: Arc<OpenDef>,
    pub args: HashMap<String, Arg>,
    pub actions: HashMap<String, Act>,
    /// The attributes for the root element (bindings in the absolute form).
    pub extra: Vec<Attr>,
    /// Slot name -> the children of the use that go there.
    pub slots: HashMap<String, Vec<usize>>,
    /// The use site: its document, file and names.
    pub caller: Option<&'a Env<'a>>,
    pub caller_binders: Vec<usize>,
    pub caller_doc: &'a Document,
    pub caller_file: Option<&'a str>,
    /// The use the use site itself is in (`MarkupNode::site`).
    pub caller_site: u32,
    /// How many components were being copied at the use site.
    pub stack_len: usize,
}

/// The names of the place that is being copied.
pub(crate) struct Names<'a> {
    pub env: Option<&'a Env<'a>>,
    /// The `<repeat>`s whose row `item` can name here, the outermost
    /// first: for each its number among the repeats of the output around
    /// this place.
    pub binders: &'a [usize],
    /// The number of repeats of the output around this place.
    pub depth: usize,
    /// Write rows in the absolute form (for what a use site gives: it is
    /// put in at another depth).
    pub abs: bool,
    /// Set when a row further out than the nearest is named (`item$1`).
    pub outer: &'a std::cell::Cell<bool>,
}

pub(crate) const ITEM_HIDDEN: &str = "'item' here is not the row of a <repeat> of this component, and a component does not see the row of the place that uses it; give the row as a prop: props=\"row:record\" and <the-component row={item}/>, then read {row.field}";

/// `item`, `item$2` (the row 2 repeats further out), `item$a3` (the row
/// of repeat 3 of the output) or `item$b2` (2 repeats outside the
/// document): the level or the absolute number.
enum Row {
    Level(usize),
    Abs(isize),
}

fn row_of(head: &str) -> Option<Row> {
    let rest = head.strip_prefix("item")?;
    if rest.is_empty() {
        return Some(Row::Level(0));
    }
    let rest = rest.strip_prefix('$')?;
    if let Some(n) = rest.strip_prefix('a') {
        return n.parse::<isize>().ok().map(Row::Abs);
    }
    if let Some(n) = rest.strip_prefix('b') {
        return n.parse::<isize>().ok().map(|n| Row::Abs(-n));
    }
    rest.parse::<usize>().ok().map(Row::Level)
}

fn row_text(abs: isize, names: &Names) -> String {
    if names.abs {
        return if abs >= 0 { format!("item$a{abs}") } else { format!("item$b{}", -abs) };
    }
    match names.depth as isize - 1 - abs {
        0 => "item".to_string(),
        l => {
            names.outer.set(true);
            format!("item${}", l.max(0))
        }
    }
}

/// Is `text` one path (and not `true`, `false`, `null` or a number)?
pub(crate) fn is_path(text: &str) -> bool {
    !text.is_empty()
        && !matches!(text, "true" | "false" | "null")
        && !text.as_bytes()[0].is_ascii_digit()
        && !text.starts_with('.')
        && !text.ends_with('.')
        && !text.contains("..")
        && text.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c == b'.')
}

/// A value as the expression language writes it.
pub(crate) fn literal(v: &Value) -> Option<String> {
    Some(match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) if *i < 0 => format!("({i})"),
        Value::Int(i) => i.to_string(),
        Value::Float(f) if *f < 0.0 => format!("({})", expr::number_text(*f)),
        Value::Float(f) if f.is_finite() => expr::number_text(*f),
        Value::String(s) => quote(s),
        _ => return None,
    })
}

pub(crate) fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A scope with no signals: for an expression that reads none.
struct NoNames;
impl expr::Scope for NoNames {
    fn get(&mut self, _: usize) -> Value {
        Value::Null
    }
    fn rows(&mut self, _: usize) -> Option<usize> {
        None
    }
    fn each(&mut self, _: usize, _: &str, _: &mut dyn FnMut(&Value)) {}
}

/// The value of `text` when it reads no signal (only constants are left).
pub(crate) fn constant(text: &str) -> Option<Value> {
    let e = Expr::parse(text, false).ok()?;
    if !e.names.is_empty() {
        return None;
    }
    let (v, bad) = e.eval(&mut NoNames);
    (!bad).then_some(v)
}

/// What one name of an expression of the place `names` becomes. None: it
/// stays. `path_only`: the place takes a path (`bind`, `each`, the list of
/// `len()`, the target of a handler).
pub(crate) fn map_name(names: &Names, path: &str, path_only: bool) -> Result<Option<String>, String> {
    let (head, rest) = match path.find('.') {
        Some(i) => path.split_at(i),
        None => (path, ""),
    };
    if let Some(row) = row_of(head) {
        let abs = match row {
            Row::Abs(a) => a,
            Row::Level(k) if k < names.binders.len() => names.binders[names.binders.len() - 1 - k] as isize,
            Row::Level(_) if names.env.is_some() => return Err(ITEM_HIDDEN.to_string()),
            Row::Level(k) => -((k - names.binders.len()) as isize) - 1,
        };
        let new = format!("{}{rest}", row_text(abs, names));
        return Ok((new != path).then_some(new));
    }
    let Some(env) = names.env else { return Ok(None) };
    if head == "slots" && !rest.is_empty() {
        let slot = &rest[1..];
        let slot = if slot == "default" { "" } else { slot };
        if !env.def.slots.iter().any(|s| s == slot) {
            return Err(format!("{path}: <{}> has no slot '{slot}'", env.def.name));
        }
        if path_only {
            return Err(format!("{path} is true or false, not a path"));
        }
        return Ok(Some(env.slots.get(slot).is_some_and(|c| !c.is_empty()).to_string()));
    }
    let Some(arg) = env.args.get(head) else { return Ok(None) };
    let what = |kind: &str| {
        let need = if path_only { "a path is needed here" } else { "it has no fields" };
        format!("'{path}': the prop '{head}' of <{}> got {kind}, and {need}; give it a path, like {head}={{user}} or {head}={{item}}", env.def.name)
    };
    match arg {
        Arg::Const(_) if !rest.is_empty() || path_only => Err(what("a constant")),
        Arg::Const(c) => Ok(Some(c.clone())),
        Arg::Expr(_) if !rest.is_empty() || path_only => Err(what("an expression")),
        Arg::Expr(e) => Ok(Some(format!("({})", place(e, names)?))),
        Arg::Path(p) => Ok(Some(format!("{}{rest}", place_path(p, names)))),
    }
}

/// A path in the absolute form, as the place `names` writes it.
fn place_path(path: &str, names: &Names) -> String {
    let (head, rest) = match path.find('.') {
        Some(i) => path.split_at(i),
        None => (path, ""),
    };
    match row_of(head) {
        Some(Row::Abs(a)) => format!("{}{rest}", row_text(a, names)),
        _ => path.to_string(),
    }
}

/// An expression in the absolute form, as the place `names` writes it.
pub(crate) fn place(text: &str, names: &Names) -> Result<String, String> {
    if names.abs {
        return Ok(text.to_string());
    }
    let handler = expr::is_assignment(text);
    Ok(rewrite(text, handler, &mut |p, _| Ok(Some(place_path(p, names))))?.unwrap_or_else(|| text.to_string()))
}

/// What a name of an expression becomes (the name, and whether its place
/// takes a path only). None: it stays.
pub(crate) type MapName<'a> = dyn FnMut(&str, bool) -> Result<Option<String>, String> + 'a;

/// `src` with each of its names given to `f` (the name, and whether the
/// place takes a path only) and replaced by what `f` returns. None:
/// nothing changed, or `src` does not parse (the load reports that).
pub(crate) fn rewrite(src: &str, handler: bool, f: &mut MapName) -> Result<Option<String>, String> {
    let Ok(spans) = expr::name_spans(src, handler) else { return Ok(None) };
    let mut out = String::new();
    let mut from = 0;
    let mut changed = false;
    for s in spans {
        let name = &src[s.at..s.at + s.len];
        if let Some(new) = f(name, s.path_only)?
            && new != name
        {
            out.push_str(&src[from..s.at]);
            out.push_str(&new);
            from = s.at + s.len;
            changed = true;
        }
    }
    if !changed {
        return Ok(None);
    }
    out.push_str(&src[from..]);
    Ok(Some(out))
}

/// What `name={text}` of a copied node becomes.
pub(crate) enum Bound {
    Same,
    /// A new text between the braces.
    Text(String),
    /// Only constants were left: the value.
    Value(Value),
}

/// Rewrite what is between the braces of `name={text}` for the place
/// `names`. `each`: the attribute is the list of a `<repeat>`.
pub(crate) fn rewrite_binding(name: &str, text: &str, each: bool, names: &Names) -> Result<Bound, String> {
    let t = text.trim();
    let mut f = |p: &str, only: bool| map_name(names, p, only);
    if let Some(path) = t.strip_prefix("bind").filter(|r| r.starts_with(char::is_whitespace)) {
        let path = path.trim();
        return Ok(match f(path, true)? {
            Some(new) => Bound::Text(format!("bind {new}")),
            None => Bound::Same,
        });
    }
    if each {
        if !is_path(t) {
            return Ok(Bound::Same); // (the build says what is wrong)
        }
        return Ok(f(t, true)?.map_or(Bound::Same, Bound::Text));
    }
    let handler = name.starts_with("on-") && expr::is_assignment(t);
    let Some(new) = rewrite(t, handler, &mut f)? else { return Ok(Bound::Same) };
    if !handler
        && !names.abs
        && let Some(v) = constant(&new)
    {
        return Ok(Bound::Value(v));
    }
    Ok(Bound::Text(new))
}

/// Rewrite a text with bindings (`Hello {name}`). Ok(None): it stays.
/// The flag is true when no binding is left: the text is plain now.
pub(crate) fn rewrite_text(text: &str, names: &Names) -> Result<Option<(String, bool)>, String> {
    let Ok(parts) = expr::split(text) else { return Ok(None) };
    let mut out = String::new();
    let mut changed = false;
    let mut plain = true;
    for p in &parts {
        match p {
            expr::Part::Text(t) => out.push_str(t),
            expr::Part::Expr(e) => {
                let new = rewrite(e, false, &mut |p, only| map_name(names, p, only))?;
                changed |= new.is_some();
                let e = new.as_deref().unwrap_or(e);
                // (a value with a brace stays an expression: a brace in a
                // text with bindings starts one)
                let value = new.as_ref().and_then(|n| constant(n)).filter(|v| !matches!(v, Value::String(s) if s.contains(['{', '}'])));
                match value {
                    // (null, true and false show as nothing, as in JSX)
                    Some(Value::Null | Value::Bool(_)) => {}
                    Some(v) => out.push_str(&expr::text(&v)),
                    None => {
                        plain = false;
                        out.push('{');
                        out.push_str(e);
                        out.push('}');
                    }
                }
            }
        }
    }
    if !changed {
        return Ok(None);
    }
    if plain {
        out = rf_markup::plain_text(&out).into_owned();
    }
    Ok(Some((out, plain)))
}

/// The constant a prop gets from `name="text"` at a use site (or from its
/// default), by its kind.
pub(crate) fn const_arg(p: &PropSpec, text: Option<&str>) -> Result<Arg, String> {
    let bad = |want: &str| format!("{}=\"{}\": the prop takes {want}", p.name, text.unwrap_or(""));
    if p.bind || p.shape != Shape::Value {
        let what = if p.bind { "a signal to write: {bind path}" } else { "a path in braces, like {item} or {user}" };
        return match text {
            Some(_) => Err(bad(what)),
            None => Err(format!("the prop '{}' is missing; it takes {what}", p.name)),
        };
    }
    Ok(Arg::Const(match &p.kind {
        Some(Kind::Int) => match text.map(str::trim) {
            None | Some("") => "0".into(),
            Some(t) => literal(&Value::Int(t.parse().map_err(|_| bad("a whole number"))?)).unwrap_or_default(),
        },
        Some(Kind::Float) => match text.map(str::trim) {
            None | Some("") => "0".into(),
            Some(t) => literal(&Value::Float(t.parse().map_err(|_| bad("a number"))?)).unwrap_or_default(),
        },
        Some(Kind::Bool) => match text.map(str::trim) {
            None | Some("false") => "false".into(),
            Some("" | "true") => "true".into(),
            Some(_) => return Err(bad("true or false")),
        },
        Some(Kind::Enum(_)) => match text.map(str::trim) {
            None => quote(p.words.first().map_or("", String::as_str)),
            Some(t) if p.words.iter().any(|w| w == t) => quote(t),
            Some(_) => return Err(bad(&format!("one of: {}", p.words.join(", ")))),
        },
        _ => quote(text.unwrap_or("")),
    }))
}

/// The attribute a constant value becomes: None when it is null (the
/// attribute is left out).
pub(crate) fn value_attr(v: &Value) -> Option<AttrValue> {
    match v {
        Value::Null => None,
        Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::String(_) => Some(AttrValue::String(expr::text(v))),
        _ => None,
    }
}

/// `class` or `style` of the root with what the use site gave: the two
/// joined (`class`: with a space; `style`: the caller's last, so it wins).
/// A side that is empty adds nothing, also when it is a binding that has
/// no value while the page runs: a style is `a; b` only when both are
/// there, and else the one that is.
pub(crate) fn join_attr(name: &str, root: &AttrValue, given: &AttrValue) -> AttrValue {
    let sep = if name == "style" { "; " } else { " " };
    let piece = |v: &AttrValue| match v {
        AttrValue::String(s) => quote(s),
        AttrValue::Binding(b) => format!("({})", b.trim()),
        AttrValue::Flag => quote(""),
    };
    // (a style: without the space and the `;` at its ends)
    let text = |v: &AttrValue| match v {
        AttrValue::String(s) if name == "style" => Some(s.trim().trim_end_matches(';').trim_end().to_string()),
        AttrValue::String(s) => Some(s.clone()),
        AttrValue::Flag => Some(String::new()),
        AttrValue::Binding(_) => None,
    };
    match (text(root), text(given)) {
        (Some(a), _) if a.trim().is_empty() => given.clone(),
        (_, Some(b)) if b.trim().is_empty() => root.clone(),
        (Some(a), Some(b)) => AttrValue::String(format!("{a}{sep}{b}")),
        // (a class list in braces takes a list: each piece is one entry,
        // and one with no value is left out)
        _ if name == "class" => AttrValue::Binding(format!("[{}, {}]", piece(root), piece(given))),
        (Some(a), None) => AttrValue::Binding(format!("{b} ? {} + {b} : {}", quote(&format!("{a}{sep}")), quote(&a), b = piece(given))),
        (None, Some(b)) => AttrValue::Binding(format!("{a} ? {a} + {} : {}", quote(&format!("{sep}{b}")), quote(&b), a = piece(root))),
        (None, None) => AttrValue::Binding(format!("{a} ? ({b} ? {a} + {} + {b} : {a}) : {b}", quote(sep), a = piece(root), b = piece(given))),
    }
}

/// Where a use of a component is, for warnings and tools.
pub(crate) fn site_text(doc: &Document, node: usize) -> Option<String> {
    let s = doc.nodes.get(node)?.site;
    doc.sites.get((s as usize).checked_sub(1)?).map(|s| site_chain(s))
}

pub(crate) fn diag(pos: Pos, message: impl Into<String>) -> Diagnostic {
    Diagnostic { pos, message: message.into() }
}

/// The top-level elements of a template that are real elements (not a
/// `<slot>`, a `<show>` or a `<repeat>`).
pub(crate) fn top_elements(doc: &Document) -> Vec<usize> {
    doc.roots.iter().copied().filter(|&r| matches!(&doc.nodes[r].kind, NodeKind::Element { tag, .. } if !matches!(tag.as_str(), "slot" | "show" | "repeat"))).collect()
}

/// "in <avatar>, used at a.rfml:3:5, in <card>, used at page.rfml:9:1".
pub(crate) fn site_chain(site: &rf_markup::Site) -> String {
    let mut out = String::new();
    let mut at = Some(site);
    while let Some(s) = at {
        let file = if s.file.is_empty() { String::new() } else { format!("{}:", s.file) };
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(&format!("in <{}>, used at {file}{}", s.name, s.pos));
        at = s.outer.as_deref();
    }
    out
}

/// A use of a component with no node of its own: which one, and where
/// the use is written.
#[derive(Clone, Debug, PartialEq)]
pub struct ComponentUse {
    /// The name of the component.
    pub component: String,
    /// The file of the use ("" for markup given as text) and its place.
    pub file: String,
    pub line: u32,
    pub column: u32,
}

/// The kind of a markup component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentKind {
    /// `<component name="avatar">`: no node of its own. A use is replaced
    /// by the nodes of its template; the page's CSS styles them.
    Open,
    /// `<component name="card" scoped>`: a node type with a style scope.
    Scoped,
}

impl crate::Ui {
    /// The kind of the component `name`, or None when there is none.
    pub fn component_kind(&self, name: &str) -> Option<ComponentKind> {
        if self.components.open(name).is_some() {
            return Some(ComponentKind::Open);
        }
        self.component_type(name).map(|_| ComponentKind::Scoped)
    }

    /// The `doc` text and the file of a component with no node of its own
    /// (None for the file: it was defined by markup given as text).
    pub fn open_component_info(&self, name: &str) -> Option<(&str, Option<&str>)> {
        self.components.open(name).map(|d| (d.doc_text.as_str(), d.file.as_deref()))
    }

    /// The names of the components with no node of their own, sorted.
    pub fn open_components(&self) -> Vec<String> {
        let mut names: Vec<String> = self.components.open.keys().cloned().collect();
        rf_util::sort::sort(&mut names);
        names
    }

    /// The uses of components with no node of their own that made
    /// `node`: the innermost first (a component used in a component gives
    /// two). Empty for a node of the page itself, also inside a slot.
    pub fn component_uses(&self, node: crate::NodeId) -> Vec<ComponentUse> {
        let mut at = Some(node);
        while let Some(n) = at {
            if let Some(site) = self.components.sites.get(&n) {
                let mut out = Vec::new();
                let mut s = site.as_deref();
                while let Some(x) = s {
                    out.push(ComponentUse { component: x.name.to_string(), file: x.file.to_string(), line: x.pos.line, column: x.pos.col });
                    s = x.outer.as_deref();
                }
                return out;
            }
            at = self.ctx.node(n).and_then(|n| n.parent);
        }
        Vec::new()
    }

    /// " (in <avatar>, used at page.rfml:3:5)" for a node that a
    /// component made; "" for other nodes. For warnings.
    pub(crate) fn site_note(&self, node: crate::NodeId) -> String {
        if self.components.sites.is_empty() {
            return String::new();
        }
        let mut at = Some(node);
        while let Some(n) = at {
            match self.components.sites.get(&n) {
                Some(Some(site)) => return format!(" ({})", site_chain(site)),
                Some(None) => return String::new(),
                None => at = self.ctx.node(n).and_then(|n| n.parent),
            }
        }
        String::new()
    }

    /// Remember the use of a component that `node` is a top node of
    /// (built from node `i` of `doc`). The content of a slot is a top node
    /// of the place of the use (None: the page).
    pub(crate) fn note_site(&mut self, node: crate::NodeId, doc: &Arc<Document>, i: usize) {
        if doc.sites.is_empty() {
            return;
        }
        let m = &doc.nodes[i];
        let above = m.parent.map_or(0, |p| doc.nodes[p].site);
        if m.site == above && (m.parent.is_some() || m.site == 0) {
            return;
        }
        let sites = &mut self.components.sites;
        if sites.len() > 2 * self.ctx.tree().len() + 256 {
            sites.retain(|n, _| self.ctx.node(*n).is_some());
        }
        sites.insert(node, (m.site != 0).then(|| doc.sites[m.site as usize - 1].clone()));
    }

    /// Are there components with no node, or folders to look them up in?
    pub(crate) fn has_open_components(&self) -> bool {
        cfg!(feature = "components") && (!self.components.open.is_empty() || !self.components.dirs.is_empty())
    }

    /// Can `tag` be a component with no node: it is one, or it is no
    /// type and a folder of components may have it?
    pub(crate) fn may_be_open(&self, tag: &str) -> bool {
        if self.components.open(tag).is_some() {
            return true;
        }
        !self.components.dirs.is_empty() && !self.components.not_in_dirs.contains(tag) && crate::component::valid_type_name(tag) && !self.is_element(tag)
    }

    /// Is `tag` an element the engine knows (a node type, or a name of
    /// the markup itself)?
    fn is_element(&self, tag: &str) -> bool {
        matches!(tag, "slot" | "component" | "include" | "style" | "script" | "link") || self.ctx.lookup_atom(tag).is_some_and(|a| self.ctx.registry().find(a).is_some())
    }

    /// The component with no node named `tag`. A tag that is no type is
    /// looked up in the folders of `<link rel="components" href="parts/"/>`
    /// as `parts/<tag>.rfml`, once.
    pub(crate) fn open_component(&mut self, tag: &str) -> Option<Arc<OpenDef>> {
        if !cfg!(feature = "components") {
            return None; // (a build without components has none: the code for them goes)
        }
        if let Some(d) = self.components.open(tag) {
            return Some(d.clone());
        }
        if self.components.dirs.is_empty() || !self.may_be_open(tag) {
            return None;
        }
        for dir in self.components.dirs.clone() {
            let path = format!("{dir}{}.rfml", tag.replace(':', "/"));
            if !self.assets.is_sync(&path) {
                continue;
            }
            let Some(text) = self.read_asset(&path) else { continue };
            match self.load_components_from(&String::from_utf8_lossy(&text), Some(&path)) {
                Ok(_) => self.watch_file(&path, crate::assets::Use::Components),
                Err(diags) => {
                    for d in diags {
                        self.assets_warn(format!("{path}:{}: {}", d.pos, d.message.trim_start_matches(&format!("{path}: "))));
                    }
                }
            }
            if self.components.open(tag).is_none() && !self.is_element(tag) {
                self.assets_warn(format!("{path}: the file does not define the component '{tag}'"));
            }
            break;
        }
        let found = self.components.open(tag).cloned();
        if found.is_none() {
            self.components.not_in_dirs.insert(tag.to_string());
        }
        found
    }

    /// Look up the tags of `doc` that are no types in the folders of
    /// components, so that what they are is known before the document is
    /// put together.
    pub(crate) fn look_up_tags(&mut self, doc: &Document, _file: Option<&str>) {
        if self.components.dirs.is_empty() {
            return;
        }
        let tags: std::collections::HashSet<&str> = doc.nodes.iter().filter_map(|n| n.tag()).collect();
        for tag in tags {
            if self.may_be_open(tag) {
                let _ = self.open_component(tag);
            }
        }
    }

    /// Is `tag` a type whose children are a template that a widget
    /// builds per row (`Ui::add_template_type`)? Its rows are an `item`.
    pub(crate) fn is_template_tag(&self, tag: &str) -> bool {
        !self.data.template_types.is_empty() && self.ctx.lookup_atom(tag).and_then(|a| self.ctx.registry().find(a)).is_some_and(|t| self.data.template_types.contains(&t))
    }

    /// Read `<component>` (without `scoped`) at `c` of `doc`: a
    /// component with no node of its own.
    pub(crate) fn read_open(&mut self, doc: &Document, c: usize, file: Option<&str>, errors: &mut Vec<Diagnostic>) -> Option<OpenDef> {
        let pos = doc.nodes[c].pos;
        let NodeKind::Element { attrs, .. } = &doc.nodes[c].kind else { return None };
        let first_error = errors.len();
        let (mut name, mut doc_text, mut props, mut actions) = (String::new(), String::new(), Vec::new(), Vec::new());
        for a in attrs {
            let text = match &a.value {
                AttrValue::String(s) => Some(s.as_str()),
                _ => None,
            };
            match (a.name.as_str(), text) {
                ("name", Some(n)) => name = n.trim().to_string(),
                ("doc", Some(d)) => doc_text = d.to_string(),
                ("props", Some(p)) => props = crate::component::parse_props(p, a.pos, errors),
                ("actions", Some(list)) => {
                    for act in list.split_whitespace() {
                        if crate::component::valid_name(act) && !actions.iter().any(|x| x == act) {
                            actions.push(act.to_string());
                        } else {
                            errors.push(diag(a.pos, format!("actions: '{act}' is not an action name (lowercase letters, digits and '-', once each)")));
                        }
                    }
                }
                ("scoped", Some("false")) => {}
                ("state", _) => errors.push(diag(a.pos, "state= in a component with no node of its own is not built yet; keep the state in a signal of the page and give it as a bind prop (props=\"open:bind\"), or add scoped to the <component>")),
                ("base", _) => errors.push(diag(a.pos, "base= needs a node: add scoped to the <component> (a component without scoped has no node of its own)")),
                (n, _) => errors.push(diag(a.pos, format!("<component> {n}: a component without scoped has no node of its own that could have this attribute; put it on the root element of the template, or add scoped to the <component>"))),
            }
        }
        if !crate::component::valid_type_name(&name) {
            errors.push(diag(pos, format!("<component> needs name=\"...\" (lowercase letters, digits and '-'; a package name and ':' may come first, like mylib:card), found '{name}'")));
        } else if self.components.open(&name).is_none() && self.is_element(&name) {
            errors.push(diag(pos, format!("<component name=\"{name}\">: '{name}' is an element already; give the component another name")));
        }
        for p in &props {
            if matches!(p.name.as_str(), "class" | "style" | "id" | "slot" | "root" | "item" | "slots") {
                errors.push(diag(pos, format!("props: '{}' cannot be a prop: class, style and id of a use go to the root element of the template, and slot, root, item and slots have a meaning of their own", p.name)));
            }
        }
        if doc.scoped.iter().any(|&(_, owner)| owner == c) {
            errors.push(diag(pos, format!("<style scoped> needs a component with a style scope: write <component name=\"{name}\" scoped>, or use a plain <style> (the page's CSS styles the inside of a component without scoped)")));
        }
        // the template, as a document of its own
        let (mut small, _) = doc.subtrees(&doc.nodes[c].children);
        if small.files.is_empty() && doc.spans.is_none() {
            small.files.clear();
        }
        let mut slots: Vec<String> = Vec::new();
        let mut marked = None;
        let own_repeats = |small: &Document, mut i: usize| {
            let mut n = 0;
            while let Some(p) = small.nodes[i].parent {
                n += (small.nodes[p].tag() == Some("repeat") || self.is_template_tag(small.nodes[p].tag().unwrap_or(""))) as usize;
                i = p;
            }
            n
        };
        for i in 0..small.nodes.len() {
            let npos = small.nodes[i].pos;
            let in_rows = own_repeats(&small, i) > 0;
            let dynamic = small.nodes[i].dynamic;
            // `item` outside a <repeat> of the template is the caller's row: not visible
            let check = |text: &str, handler: bool, at: Pos, errors: &mut Vec<Diagnostic>, what: &str| match crate::expr::Expr::parse(text, handler) {
                Ok(e) => {
                    let names = e.names.iter().map(|n| &**n).chain(e.assign.as_deref());
                    for n in names {
                        let head = n.split('.').next().unwrap_or(n);
                        if head == "item" && !in_rows {
                            errors.push(diag(at, format!("{what}: {ITEM_HIDDEN}")));
                        }
                    }
                }
                Err(e) => errors.push(diag(at, format!("{what}: {e}"))),
            };
            match &mut small.nodes[i].kind {
                NodeKind::Text(t) => {
                    if dynamic && let Ok(parts) = crate::expr::split(t) {
                        for p in parts {
                            if let crate::expr::Part::Expr(e) = p {
                                check(e, false, npos, errors, &format!("{{{}}}", e.trim()));
                            }
                        }
                    }
                }
                NodeKind::Element { tag, attrs } => {
                    if tag == "slot" {
                        let slot = attrs.iter().find(|a| a.name == "name").and_then(|a| match &a.value {
                            AttrValue::String(s) => Some(s.trim().to_string()),
                            _ => None,
                        });
                        if attrs.iter().any(|a| a.name != "name") {
                            errors.push(diag(npos, "<slot> takes only name=\"...\""));
                        }
                        let slot = slot.unwrap_or_default();
                        if !slots.contains(&slot) {
                            slots.push(slot);
                        }
                        continue;
                    }
                    if let Some(k) = attrs.iter().position(|a| a.name == "root") {
                        attrs.remove(k);
                        if marked.replace(i).is_some() {
                            errors.push(diag(npos, "two elements have the attribute root; one element takes the attributes of a use"));
                        }
                    }
                    let is_repeat = tag == "repeat";
                    for a in attrs.iter() {
                        match &a.value {
                            AttrValue::String(s) if a.name.starts_with("on-") && s.starts_with('@') => {
                                let act = s[1..].trim();
                                if !actions.iter().any(|x| x == act) {
                                    errors.push(diag(a.pos, format!("{}=\"{s}\": the component has no action '{act}'; name it in actions=\"{act}\" of the <component>", a.name)));
                                }
                            }
                            AttrValue::Binding(b) => {
                                let t = b.trim();
                                let what = format!("{}={{{t}}}", a.name);
                                if let Some(path) = t.strip_prefix("bind").filter(|r| r.starts_with(char::is_whitespace)) {
                                    let head = path.trim().split('.').next().unwrap_or("");
                                    if head == "item" && !in_rows {
                                        errors.push(diag(a.pos, format!("{what}: {ITEM_HIDDEN}")));
                                    }
                                } else if is_repeat && a.name == "each" {
                                    // (the list is read outside the rows of this repeat)
                                    if t.split('.').next() == Some("item") && !in_rows {
                                        errors.push(diag(a.pos, format!("{what}: {ITEM_HIDDEN}")));
                                    }
                                } else {
                                    check(t, a.name.starts_with("on-") && crate::expr::is_assignment(t), a.pos, errors, &what);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        let tops = top_elements(&small);
        let root = marked.or(if tops.len() == 1 { Some(tops[0]) } else { None });
        if errors.len() > first_error {
            return None;
        }
        Some(OpenDef { name, props, actions, doc: Arc::new(small), root, slots, file: file.map(str::to_string), doc_text })
    }

    /// The template of the scoped component at `c` of `doc` uses
    /// components with no node: put them in place, inside `doc`.
    pub(crate) fn expand_in_place(&mut self, doc: &mut Document, c: usize, file: Option<&str>, errors: &mut Vec<Diagnostic>) {
        if !self.has_open_components() {
            return;
        }
        let mut uses = false;
        let mut todo: Vec<usize> = doc.nodes[c].children.clone();
        while let Some(i) = todo.pop() {
            uses |= doc.nodes[i].tag().is_some_and(|t| self.may_be_open(t));
            todo.extend(doc.nodes[i].children.iter().copied());
        }
        if !uses {
            return;
        }
        let (small, _) = doc.subtrees(&doc.nodes[c].children);
        let (new, _files, _notes, problems) = self.expand_includes(small, file);
        errors.extend(problems);
        let base = doc.nodes.len();
        let sites = doc.sites.len() as u32;
        if doc.files.is_empty() && !new.files.is_empty() {
            doc.files.push((0, file.unwrap_or_default().to_string()));
        }
        doc.files.extend(new.files.iter().map(|(at, f)| (at + base, f.clone())));
        doc.sites.extend(new.sites.iter().cloned());
        let spans = new.spans;
        for mut n in new.nodes {
            n.children.iter_mut().for_each(|k| *k += base);
            n.parent = Some(n.parent.map_or(c, |p| p + base));
            if n.site != 0 {
                n.site += sites;
            }
            doc.nodes.push(n);
        }
        if let Some(to) = &mut doc.spans {
            match spans {
                Some(from) => {
                    let first = to.attrs.len() as u32;
                    to.nodes.extend(from.nodes.iter().map(|s| rf_markup::NodeSpan { first_attr: s.first_attr + first, ..*s }));
                    to.attrs.extend(from.attrs.iter().copied());
                }
                None => to.nodes.resize(doc.nodes.len(), rf_markup::NodeSpan { first_attr: to.attrs.len() as u32, ..Default::default() }),
            }
        }
        doc.nodes[c].children = new.roots.iter().map(|r| r + base).collect();
    }

    /// The children of node `i` of `doc` as the content of a template
    /// (a `<show>`, a `<repeat>`). When a component uses itself, the use
    /// was left in the document: it is put in place now, one step, in a
    /// document that is kept for the next time.
    /// The flag is true when a use was put in place.
    pub(crate) fn lazy_template(&mut self, doc: &Arc<Document>, i: usize, children: Vec<usize>) -> (Arc<Document>, Vec<usize>, bool) {
        if !self.components.lazy {
            return (doc.clone(), children, false);
        }
        let key = (Arc::as_ptr(doc) as usize, i);
        if let Some((d, kids)) = self.components.lazy_docs.get(&key) {
            return (d.clone(), kids.clone(), !Arc::ptr_eq(d, doc));
        }
        let mut uses = false;
        let mut todo: Vec<usize> = children.clone();
        while let Some(n) = todo.pop() {
            uses |= doc.nodes[n].tag().is_some_and(|t| self.components.open(t).is_some());
            todo.extend(doc.nodes[n].children.iter().copied());
        }
        let made = if uses {
            let (small, _) = doc.subtrees(&children);
            let file = doc.file_of(i).map(str::to_string);
            let (out, _files, _notes, problems) = self.expand_includes(small, file.as_deref());
            for p in problems {
                self.frame.warn(format!("{}{}: {}", file.as_deref().map(|f| format!("{f}:")).unwrap_or_default(), p.pos, p.message));
            }
            let roots = out.roots.clone();
            (Arc::new(out), roots)
        } else {
            (doc.clone(), children)
        };
        // (the document it was made from is kept with it: its address is the key)
        self.components.lazy_keys.push(doc.clone());
        self.components.lazy_docs.insert(key, made.clone());
        (made.0, made.1, uses)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names<'a>(binders: &'a [usize], depth: usize, abs: bool) -> Names<'a> {
        Names { env: None, binders, depth, abs, outer: Box::leak(Box::new(std::cell::Cell::new(false))) }
    }

    #[test]
    fn rows_keep_their_repeat() {
        // on the page every repeat is visible: nothing changes
        let n = names(&[0, 1], 2, false);
        assert_eq!(map_name(&n, "item.x", false), Ok(None));
        // what a use site gives is written with the number of the repeat
        let n = names(&[0, 1], 2, true);
        assert_eq!(map_name(&n, "item.x", false), Ok(Some("item$a1.x".into())));
        // and put in two repeats further in, it is two rows out
        let n = names(&[], 4, false);
        assert_eq!(place("item$a1.x + 1", &n), Ok("item$2.x + 1".into()));
        assert_eq!(place("item$a3.x", &n), Ok("item.x".into()));
        // a row outside the document stays outside
        let n = names(&[], 0, true);
        assert_eq!(map_name(&n, "item", false), Ok(Some("item$b1".into())));
        assert_eq!(place_path("item$b1.t", &names(&[], 1, false)), "item$1.t");
        assert_eq!(place_path("item$b1.t", &names(&[], 0, false)), "item.t");
    }

    #[test]
    fn names_in_texts_and_keys_stay() {
        let mut seen = Vec::new();
        let out = rewrite(r#"a.b ? count(rows, "item") : plural(n, {one: item.x, other: "item"}) + len(list)"#, false, &mut |p, only| {
            seen.push((p.to_string(), only));
            Ok(Some(p.to_uppercase()))
        });
        assert_eq!(out, Ok(Some(r#"A.B ? count(ROWS, "item") : plural(N, {one: ITEM.X, other: "item"}) + len(LIST)"#.into())));
        assert_eq!(seen, [("a.b".into(), false), ("rows".into(), true), ("n".into(), false), ("item.x".into(), false), ("list".into(), true)]);
        // a handler: the target takes a path
        let mut seen = Vec::new();
        let _ = rewrite("open = !open && x.length > 0", true, &mut |p, only| {
            seen.push((p.to_string(), only));
            Ok(None)
        });
        assert_eq!(seen, [("open".into(), true), ("open".into(), false), ("x".into(), true)]);
    }

    #[test]
    fn constants_are_computed() {
        assert_eq!(constant(r#""width: " + 40 + "px""#), Some(Value::from("width: 40px")));
        assert_eq!(constant("round(40 * 0.42)"), Some(Value::Int(17)));
        assert_eq!(constant("a + 1"), None);
        assert_eq!(literal(&Value::from("a \"b\"")), Some(r#""a \"b\"""#.into()));
        assert_eq!(literal(&Value::Int(-2)), Some("(-2)".into()));
    }
}
