//! Small helpers shared by all widgets: walking the tree, registering
//! types, adding parts, copying text properties and reading screen
//! positions. They use only the public renderfi API, so widget crates
//! outside this one (like the modeler app's timeline) use them too.

use renderfi::{Atom, Context, Error, Kind, NodeId, PropDesc, Rect, TypeId, Ui, Value, atoms};

pub fn parent(ui: &Ui, node: NodeId) -> Option<NodeId> {
    ui.context().node(node)?.parent
}

pub fn children(ui: &Ui, node: NodeId) -> &[NodeId] {
    ui.context().node(node).map_or(&[], |n| &n.children)
}

/// The type of `node`.
pub fn type_of(ui: &Ui, node: NodeId) -> Option<TypeId> {
    ui.context().node(node).map(|n| n.ty)
}

/// True if `node` has exactly the type `ty`.
pub fn is(ui: &Ui, node: NodeId, ty: TypeId) -> bool {
    type_of(ui, node) == Some(ty)
}

/// True if `node` has the type named `base` or a type derived from it.
pub fn is_a(ui: &Ui, node: NodeId, base: &str) -> bool {
    match (type_of(ui, node), type_id(ui, base)) {
        (Some(t), Ok(b)) => ui.context().registry().is_a(t, b),
        _ => false,
    }
}

/// The nearest node of type `ty`, starting at `node` and going up.
pub fn closest(ui: &Ui, node: NodeId, ty: TypeId) -> Option<NodeId> {
    ancestors(ui, node).find(|&n| is(ui, n, ty))
}

/// `node`, its parent, its grandparent, ... up to the root.
pub fn ancestors(ui: &Ui, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    std::iter::successors(Some(node), |&n| parent(ui, n))
}

/// True if `node` is `ancestor` or inside it.
pub fn inside(ui: &Ui, node: NodeId, ancestor: NodeId) -> bool {
    ui.context().tree().is_ancestor(ancestor, node)
}

/// Put `child` at `index` among the children of `parent` (it moves if it
/// is elsewhere; nothing happens if it is there already).
pub fn put(ui: &mut Ui, parent: NodeId, index: usize, child: NodeId) -> Result<(), Error> {
    if children(ui, parent).get(index) == Some(&child) {
        return Ok(());
    }
    ui.insert_child(parent, index, child)
}

/// Put `new` where `old` is in its parent. `old` is detached, not destroyed.
pub fn replace(ui: &mut Ui, old: NodeId, new: NodeId) -> Result<(), Error> {
    let p = parent(ui, old).ok_or(Error::InvalidHandle { node: old })?;
    let at = children(ui, p).iter().position(|&k| k == old).ok_or(Error::NO_NODE)?;
    ui.context_mut().detach(old)?;
    ui.insert_child(p, at, new)
}

/// Copy properties from one node to another: `(from, to)` pairs. A property
/// that is not set on `from` is reset on `to`, so calling it again keeps
/// `to` in sync. Used for titles, labels and tooltips that a widget shows
/// in a text node of its own.
pub fn copy_props(ui: &mut Ui, from: NodeId, to: NodeId, pairs: &[(Atom, Atom)]) -> Result<(), Error> {
    for &(src, dst) in pairs {
        let v = ui.context().get_set(from, src).cloned().unwrap_or(Value::Null);
        ui.set(to, dst, v)?;
    }
    Ok(())
}

/// A string property (explicitly set or the type default). "" if missing.
pub fn string(ui: &Ui, node: NodeId, prop: Atom) -> String {
    ui.get(node, prop).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// A number property (explicitly set or the type default).
pub fn number(ui: &Ui, node: NodeId, prop: Atom) -> f64 {
    match ui.get(node, prop) {
        Ok(Value::Float(f)) => f,
        Ok(Value::Int(i)) => i as f64,
        _ => 0.0,
    }
}

/// A number property that a skin may set: the value set on the node, else
/// the one a stylesheet gives it (`tree-view { row-height: 24 }`), else
/// the type default.
pub fn metric(ui: &Ui, node: NodeId, prop: Atom) -> f64 {
    match ui.cascaded(node, prop) {
        Ok(Value::Float(f)) => f,
        Ok(Value::Int(i)) => i as f64,
        Ok(Value::Length(l)) => l.value as f64,
        _ => 0.0,
    }
}

/// A CSS length or time as a number: `12`, `12px`, `0.2s` (seconds) and
/// `120ms` (also seconds: 0.12). None when it is not a number.
pub fn parse_number(text: &str) -> Option<f64> {
    let t = text.trim();
    let (digits, scale) = match t {
        _ if t.ends_with("ms") => (&t[..t.len() - 2], 0.001),
        _ if t.ends_with("px") => (&t[..t.len() - 2], 1.0),
        _ if t.ends_with('s') => (&t[..t.len() - 1], 1.0),
        _ => (t, 1.0),
    };
    digits.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| v * scale)
}

/// The CSS variable `name` in effect at `node` as a number (pixels, or
/// seconds for a time), or `fallback`. This is how a skin sets what the
/// widgets' code needs to know: gaps, delays, the length of a closing
/// animation. Read it when something happens (a popup opens), not every frame.
pub fn var_number(ui: &Ui, node: NodeId, name: &str, fallback: f64) -> f64 {
    ui.css_var(node, name).and_then(parse_number).unwrap_or(fallback)
}

pub fn flag(ui: &Ui, node: NodeId, prop: Atom) -> bool {
    ui.get(node, prop) == Ok(Value::Bool(true))
}

/// Whether `node` is in the top layer (`top-layer`): set on it or by its
/// type (known before the first layout), or by a stylesheet (after it).
pub fn in_top_layer(ui: &Ui, node: NodeId) -> bool {
    match ui.context().get_set(node, atoms::TOP_LAYER) {
        Some(v) => *v == Value::Bool(true),
        None => flag(ui, node, atoms::TOP_LAYER) || ui.in_top_layer(node),
    }
}

/// Whether `node` is laid out right to left (CSS `direction: rtl`, set by
/// `dir="rtl"` on it or on a node above it). Before the first layout only
/// the `dir` attributes count.
pub fn is_rtl(ui: &Ui, node: NodeId) -> bool {
    if let Some(l) = ui.layout(node) {
        return l.style.text.rtl;
    }
    std::iter::once(node)
        .chain(ancestors(ui, node))
        .find_map(|n| match ui.get(n, atoms::DIR) {
            Ok(Value::Atom(a)) if a == atoms::RTL => Some(true),
            Ok(Value::Atom(a)) if a == atoms::LTR => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

/// Where `node` is on screen: its box, scrolled and transformed like the
/// picture (`Ui::screen_rect`). Popups and tooltips are placed next to it.
/// To see where the pointer is inside a node, use [`local_point`]: a node
/// that is scaled or turned is not this box.
pub fn screen_rect(ui: &Ui, node: NodeId) -> Option<Rect> {
    ui.screen_rect(node)
}

/// Where the layout box of `node` is on screen without the node's own
/// transform: scrolled and transformed like its parent. This is the place
/// [`place_at`] sets. (A dialog that grows while it opens is dragged by
/// the place it rests at, not by its picture of the moment.)
pub fn resting_rect(ui: &Ui, node: NodeId) -> Option<Rect> {
    let r = ui.layout(node)?.rect;
    // (the top layer is placed against the window, whatever is above it)
    if in_top_layer(ui, node) {
        return Some(r);
    }
    let Some(p) = parent(ui, node) else { return Some(r) };
    // the parent's own scroll offset moves its children, not the parent
    let (sx, sy) = ui.scroll_offset(p);
    Some(renderfi::map_rect(&ui.node_to_screen(p)?, &Rect::new(r.x - sx, r.y - sy, r.width, r.height)))
}

/// The window point (x, y) seen from `node`: counted from the top left
/// corner of its box, in the node's own pixels (scrolling and transforms
/// undone). Also gives the size of the box. Widgets that follow the pointer
/// use it, so a slider inside a popup that grows still tracks the pointer.
pub fn local_point(ui: &Ui, node: NodeId, x: f32, y: f32) -> Option<((f32, f32), (f32, f32))> {
    let r = ui.layout(node)?.rect;
    let (px, py) = renderfi::map_point(&ui.screen_to_node(node)?, x, y);
    Some(((px - r.x, py - r.y), (r.width, r.height)))
}

// ---- registering types ------------------------------------------------------

/// A new property for [`add_type`].
pub fn prop(name: &str, kind: Kind, default: impl Into<Value>, doc: &str) -> PropDesc {
    PropDesc::new(name, kind, default).with_doc(doc)
}

/// The form rule `validate` (rf-app-kit checks it inside a `form`).
pub(crate) fn validate_prop() -> PropDesc {
    prop("validate", Kind::String, "", "Form validation: names of validators the app registered, separated by spaces.")
}

/// The form rules `required` (what it means for this widget) and `validate`.
pub(crate) fn rules(required: &str) -> Vec<PropDesc> {
    vec![prop("required", Kind::Bool, false, required), validate_prop()]
}

/// Register a type that derives from `base`. `defaults` gives other default
/// values to properties of the base (as CSS text), so stylesheets can still
/// change them. The engine reads type defaults everywhere (cursor, role,
/// handlers, ...), so a widget sets them once here, not on every node.
/// `props` are new properties.
///
/// The types in [`NO_TEXT_SELECT`] also get `user-select: none`.
pub fn add_type(ctx: &mut Context, name: &str, base: &str, doc: &str, defaults: &[(&str, &str)], props: Vec<PropDesc>) -> Result<TypeId, Error> {
    let mut defaults: Vec<(&str, Value)> = defaults.iter().map(|&(p, v)| (p, Value::from(v))).collect();
    if NO_TEXT_SELECT.contains(&name) && !defaults.iter().any(|(p, _)| *p == "user-select") {
        defaults.push(("user-select", Value::from("none")));
    }
    ctx.add_type(name, base, doc, &defaults, props)
}

/// The error for a type name that is not registered. It names the type
/// and the closest registered name.
#[cold]
pub fn unknown_type(ui: &Ui, name: &str) -> Error {
    let ctx = ui.context();
    let r = ctx.registry();
    let names: Vec<_> = r.ids().filter_map(|t| r.get(t).and_then(|i| ctx.atom_name(i.name))).collect();
    Error::unknown_type(name, names.iter().map(|n| &**n))
}

/// Widget chrome: the user cannot select its text with the mouse, as in
/// browsers (a drag on a button, a menu or a tab does not select its text,
/// and a selection that runs over it leaves its text out). Plain text,
/// labels, read-only values and messages stay selectable. These types get
/// `user-select: none` as a default, so a stylesheet can still set `text`.
pub const NO_TEXT_SELECT: &[&str] = &[
    // buttons and the like
    "button", "dialog-button", "toast-action", "search-clear", "password-toggle", "crumb", "crumb-more", "carousel-arrow", "carousel-dots",
    // choices: the label inside the control belongs to it
    "select", "checkbox", "toggle", "radio", "segmented", "slider", "number-field", "color-picker", "time-picker",
    // menus, popups and tooltips
    "menu-bar", "menu", "menu-item", "context-menu", "popup", "tooltip",
    // tabs, toolbars, headers: rows that are clicked or dragged
    "tab-strip", "toolbar", "accordion-header", "prop-category", "dialog-header", "dock-tabs", "dock-handle",
    // rows: a press there selects the row
    "tree-columns", "tree-row",
    // the calendar and the time ruler
    "calendar-day", "calendar-nav", "calendar-today", "time-ruler",
];

/// Look up a type id by name.
pub fn type_id(ui: &Ui, name: &str) -> Result<TypeId, Error> {
    let ctx = ui.context();
    ctx.registry().find(ctx.intern(name)).ok_or_else(|| unknown_type(ui, name))
}

/// The root node and its size: popups are placed inside it.
pub fn root_rect(ui: &Ui) -> Option<(NodeId, Rect)> {
    let root = ui.context().root()?;
    Some((root, ui.layout(root)?.rect))
}

/// Set `left` and `top` of an absolutely placed node, from screen
/// coordinates. They count from its parent's padding box (the root, or a
/// dialog for popups opened inside one), or from the window's corner for
/// a node in the top layer.
pub fn place_at(ui: &mut Ui, node: NodeId, x: f32, y: f32) -> Result<(), Error> {
    if in_top_layer(ui, node) {
        ui.set(node, atoms::LEFT, x.round())?;
        return ui.set(node, atoms::TOP, y.round());
    }
    let base = parent(ui, node).or_else(|| ui.context().root());
    // the point inside the parent, in the parent's own pixels (it may be scaled)
    let (x, y) = base.and_then(|p| Some((local_point(ui, p, x, y)?.0, ui.layout(p)?.style.layout.border))).map_or((x, y), |((x, y), b)| (x - b.left, y - b.top));
    ui.set(node, atoms::LEFT, x.round())?;
    ui.set(node, atoms::TOP, y.round())
}

// ---- parts: the child nodes a widget makes --------------------------------

/// Add a node of type `ty` with `class` (may be empty) at position `index` of `parent`.
/// The node is a part of the widget `parent` belongs to: stylesheets reach
/// it as `widget::part(name)` too (see [`part_names`]).
pub fn add(ui: &mut Ui, parent: NodeId, index: usize, ty: &str, class: &str) -> Result<NodeId, Error> {
    let node = ui.add(None, ty, "")?;
    if !class.is_empty() {
        ui.set(node, atoms::CLASS, class)?;
    }
    ui.insert_child(parent, index, node)?;
    // a part inside a part belongs to the same widget
    let host = ui.context().node(parent).filter(|p| !p.host.is_null() && p.get_set(atoms::PART).is_some()).map_or(parent, |p| p.host);
    mark_part(ui, node, host, ty, class)?;
    part_template(ui, node, host, ty)?;
    Ok(node)
}

/// A skin can put a template inside a part: a markup component named
/// `<part type>-skin` (`slider-thumb-skin`). When one is defined, an
/// instance of it is made inside every new part of that type, as
/// `widget::part(<name>-skin)`. The part itself stays (the widget places
/// it and it takes the input); the template is what it shows. Parts that
/// are an `svg` or a text take no template.
fn part_template(ui: &mut Ui, part: NodeId, host: NodeId, ty: &str) -> Result<(), Error> {
    let name = format!("{ty}-skin");
    if ui.component_type(&name).is_none() || is_a(ui, part, "svg") || is_a(ui, part, "text") {
        return Ok(());
    }
    let inside = ui.add(Some(part), &name, "")?;
    mark_part(ui, inside, host, &name, "")
}

/// The names a part has for `::part(name)`: its type name and its classes,
/// each without its first word (`slider-thumb` is `thumb`, `.check-mark`
/// is `mark`, `tree-column-grip` is `column-grip`, `number-arrow.dec` is
/// `arrow dec`). A plain `svg` without a class is `icon`. Plain boxes and
/// texts have only the names of their classes.
pub fn part_names(ty: &str, class: &str) -> String {
    let short = |name: &'_ str| name.split_once('-').map_or(name, |(_, rest)| rest).to_string();
    let plain = matches!(ty, "box" | "text" | "svg" | "input" | "image" | "node" | "textarea" | "canvas");
    let mut names: Vec<String> = Vec::new();
    if !plain {
        names.push(short(ty));
    }
    names.extend(class.split_ascii_whitespace().map(short));
    if names.is_empty() && ty == "svg" {
        names.push("icon".into());
    }
    names.dedup();
    names.join(" ")
}

/// Make `node` a part of the widget `host`: `host::part(name)` in a
/// stylesheet then matches it, for every name of [`part_names`]. A node
/// that has a `part` already keeps it.
pub fn mark_part(ui: &mut Ui, node: NodeId, host: NodeId, ty: &str, class: &str) -> Result<(), Error> {
    if ui.context().get_set(node, atoms::PART).is_none() {
        let names = part_names(ty, class);
        if names.is_empty() {
            return Ok(());
        }
        ui.set(node, atoms::PART, names)?;
    }
    ui.context_mut().set_host(node, host)
}

/// Make every node below `root` a part of `host` (see [`mark_part`]): for
/// subtrees a widget makes without [`add`] (a popup, a toast, a tab strip).
/// Nodes for which `skip` is true are left alone with all below them:
/// widgets inside (they have parts of their own) and the app's content.
pub fn adopt_parts(ui: &mut Ui, host: NodeId, root: NodeId, skip: &dyn Fn(&Ui, NodeId) -> bool) -> Result<(), Error> {
    let mut stack: Vec<NodeId> = children(ui, root).to_vec();
    while let Some(n) = stack.pop() {
        if skip(ui, n) {
            continue;
        }
        let ctx = ui.context();
        let ty = ctx.type_info(n).and_then(|t| ctx.atom_name(t.name)).unwrap_or_default();
        let class = string(ui, n, atoms::CLASS);
        mark_part(ui, n, host, &ty, &class)?;
        stack.extend(children(ui, n).iter().copied());
    }
    Ok(())
}

/// Add an icon (a registered svg) to `parent`. A press on it goes to the
/// nearest handler above it, like on any other child.
pub fn icon(ui: &mut Ui, parent: NodeId, index: usize, src: &str, class: &str) -> Result<NodeId, Error> {
    let node = add(ui, parent, index, "svg", class)?;
    ui.set(node, atoms::SRC, src)?;
    Ok(node)
}

/// The `i`-th child of `node`.
pub fn part(ui: &Ui, node: NodeId, i: usize) -> Result<NodeId, Error> {
    children(ui, node).get(i).copied().ok_or(Error::NO_NODE)
}

/// Show or hide a node (`display: none`).
/// Showing goes back to the stylesheet's display, or to `flex` when the
/// type hides the node by default.
pub fn show(ui: &mut Ui, node: NodeId, on: bool) -> Result<(), Error> {
    if !on {
        return ui.set(node, atoms::DISPLAY, atoms::NONE);
    }
    ui.set(node, atoms::DISPLAY, Value::Null)?;
    if ui.get(node, atoms::DISPLAY)? == Value::Atom(atoms::NONE) {
        ui.set(node, atoms::DISPLAY, atoms::FLEX)?;
    }
    Ok(())
}

/// The first node with `class` at or below `root`, in tree order.
pub fn find_class(ui: &Ui, root: NodeId, class: &str) -> Option<NodeId> {
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if ui.has_class(n, class) {
            return Some(n);
        }
        stack.extend(children(ui, n).iter().rev());
    }
    None
}
