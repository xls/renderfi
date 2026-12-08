//! Questions about the tree that tests, tools and AI agents ask: which
//! nodes a CSS selector matches, and what value a property has after the
//! stylesheets. The frame's own matching and cascade code answers them, so
//! the answers are what the styling saw.

use crate::frame::{El, ElEnv};
use crate::{Diagnostic, NodeId, PaintState, Ui, Value, flags};
use rf_markup::Selector;

impl Ui {
    /// All nodes in the tree that match a CSS selector list (`".row > text,
    /// #save"`), in tree order. State pseudo-classes (`:hover`, `:focus`,
    /// `:checked`) see the current input state.
    pub fn select(&self, selectors: &str) -> Result<Vec<NodeId>, Diagnostic> {
        self.select_in(None, selectors, usize::MAX)
    }

    /// Like `select`, but with a `scope` only its descendants are searched
    /// (`None`: the whole tree, the root included), and at most `limit`
    /// nodes are returned (the walk stops there: `limit` 1 finds the first).
    ///
    /// The nodes of a sandboxed document (`load_document`) are found only
    /// when `scope` is its container or a node inside it: a search of the
    /// app's tree never returns a node that a document named like one of
    /// the app's.
    pub fn select_in(&self, scope: Option<NodeId>, selectors: &str, limit: usize) -> Result<Vec<NodeId>, Diagnostic> {
        let list = rf_markup::parse_selectors(selectors)?;
        let start: Vec<NodeId> = match scope {
            Some(s) => self.ctx.node(s).map(|n| n.children.iter().rev().copied().collect()).unwrap_or_default(),
            None => self.ctx.root().into_iter().collect(),
        };
        Ok(self.select_parsed(&list, start, limit))
    }

    /// True if `node` matches the CSS selector list.
    pub fn matches(&self, node: NodeId, selectors: &str) -> Result<bool, Diagnostic> {
        let list = rf_markup::parse_selectors(selectors)?;
        let tables = self.frame.names(&self.ctx);
        let (types, names) = (&tables.types, &tables.atoms);
        Ok(self.ctx.node(node).is_some() && self.match_any(&list, node, types, names))
    }

    /// Walk from `stack` (popped from the end) in tree order.
    fn select_parsed(&self, list: &[Selector], mut stack: Vec<NodeId>, limit: usize) -> Vec<NodeId> {
        let tables = self.frame.names(&self.ctx);
        let (types, names) = (&tables.types, &tables.atoms);
        let mut out = Vec::new();
        while let Some(n) = stack.pop() {
            let Some(node) = self.ctx.node(n) else { continue };
            if self.match_any(list, n, types, names) {
                out.push(n);
                if out.len() >= limit {
                    break;
                }
            }
            if self.sandbox.active() && self.sandbox.doc(n).is_some() {
                continue; // the inside of a sandboxed document
            }
            stack.extend(node.children.iter().rev());
        }
        out
    }

    fn match_any(&self, list: &[Selector], id: NodeId, types: &[std::sync::Arc<str>], names: &[std::sync::Arc<str>]) -> bool {
        let el = El { ctx: &self.ctx, id, env: &ElEnv { type_names: types, atom_names: names, states: &self.input.states, containers: &self.frame.containers, vars: &self.frame.vars, generated: self.frame.generated, starting: rf_core::NodeId::NULL, names: None } };
        list.iter().any(|s| rf_markup::matches(s, el))
    }

    /// The value of the property `prop` (a CSS name like
    /// `"background-color"`) at `node` after the last update: set on the
    /// node, else from the stylesheets, else inherited, else the type's
    /// default. Colors, the text color and opacity are the values painted in
    /// the last frame, so a running transition shows its current step.
    /// `None` if the node is not laid out or has no such property.
    ///
    /// A shorthand and its longhands give the same answer whatever form
    /// the rules used: `padding-top` reads `padding: 2px 10px`, and
    /// `padding` is made from the four sides (`padding: 2px 10px` with
    /// `padding-top: 7px` is `7 10 2 10`). A shorthand whose own kind
    /// cannot hold the longhands (`border-radius: 4px 8px`), or that is no
    /// property of its own (`border`, `font`, `flex`), is its text as
    /// [`Ui::computed_text`] writes it.
    pub fn computed(&self, node: NodeId, prop: &str) -> Option<Value> {
        let l = self.layout(node)?;
        let paint = &l.style.paint;
        match prop {
            "background-color" => return Some(Value::Color(paint.background)),
            "border-color" => {
                let sides = side_colors(paint);
                return Some(match sides.iter().all(|c| *c == sides[0]) {
                    true => Value::Color(sides[0]),
                    false => Value::from(self.computed_text(node, prop)?.as_str()),
                });
            }
            "color" => return Some(Value::Color(l.style.text.color)),
            "opacity" => return Some(Value::Float(paint.opacity as f64)),
            _ => {}
        }
        if let Some(side) = border_side(prop, "color") {
            return Some(Value::Color(side_colors(paint)[side]));
        }
        let decls = self.sheet_decls(node)?;
        // a piece of rich text (`span`, `b`, `i`...) is inline: its type
        // has the default of every node (`flex`) but it never lays out
        // children as a box, it flows in its text
        if prop == "display"
            && let Some(a) = self.ctx.lookup_atom(prop)
            && let Some(n) = self.ctx.node(node)
            && self.is_span_type(n.ty)
            && self.own_value(node, prop, a, &decls).is_none()
        {
            return Some(Value::Atom(self.ctx.lookup_atom("inline")?));
        }
        let v = self.computed_in(node, prop, &decls)?;
        // a button, input, select or textarea is never `inline`: it
        // computes to `inline-block`, as in a browser
        if prop == "display"
            && matches!(&v, Value::Atom(a) if self.ctx.atom_name(*a).as_deref() == Some("inline"))
            && self.html_preset()
            && let Some(name) = self.ctx.type_info(node).and_then(|t| self.ctx.atom_name(t.name))
            && matches!(&*name, "button" | "input" | "select" | "textarea" | "number-field" | "combo-box" | "date-picker" | "time-picker" | "file-input")
        {
            return Some(Value::Atom(self.ctx.lookup_atom("inline-block")?));
        }
        Some(v)
    }

    /// The value of `prop` at `node` as getComputedStyle writes it in a
    /// browser: lengths in px, colors as `rgb()`, a shorthand as Chromium
    /// writes it from its longhands (`padding: 2px 10px`, `border: 2px
    /// dashed rgb(0, 0, 255)`, `flex: 1 1 0%`), and an empty text where the
    /// longhands cannot be written as the shorthand (`border` with sides
    /// that differ). `None` if the node is not laid out or has no such
    /// property. (Percentages stay percentages: they are not resolved to
    /// pixels. Logical sides are taken as left to right, top to bottom.)
    pub fn computed_text(&self, node: NodeId, prop: &str) -> Option<String> {
        let l = self.layout(node)?;
        let decls = self.sheet_decls(node)?;
        if let Some(text) = self.shorthand_text(node, prop, &decls) {
            return Some(text);
        }
        let text = css_text(&self.ctx, prop, &self.computed(node, prop)?);
        // (a color that follows the text color is the text color)
        Some(match text.eq_ignore_ascii_case("currentcolor") {
            true => rgb_text(l.style.text.color),
            false => text,
        })
    }

    /// [`Ui::computed`] with the declarations the sheets give `node`.
    fn computed_in(&self, node: NodeId, prop: &str, decls: &[(String, String)]) -> Option<Value> {
        let a = self.ctx.lookup_atom(prop).filter(|a| self.ctx.has_property(node, *a));
        // a shorthand whose longhands are declared, or that is no property
        // of its own: made from the longhands
        if let Some(longhands) = rf_markup::shorthand_longhands(prop) {
            let declared = |l: &String| decls.iter().any(|(n, _)| n == l || rf_markup::is_longhand_of(prop, n)) || self.ctx.lookup_atom(l).is_some_and(|la| self.ctx.get_set(node, la).is_some());
            if (a.is_none() || longhands.iter().any(declared))
                && let Some(text) = self.shorthand_text(node, prop, decls)
            {
                return Some(match a.filter(|_| fits(&text)).and_then(|a| self.ctx.convert(node, a, &Value::from(text.as_str())).ok()) {
                    Some(v) => v,
                    None => Value::from(text.as_str()),
                });
            }
        }
        let a = a?;
        let info = self.ctx.type_info(node)?.property(a)?;
        if let Some(v) = self.own_value(node, prop, a, decls) {
            return Some(v);
        }
        let parent = self.ctx.node(node)?.parent;
        if info.flags & flags::INHERITED != 0
            && let Some(p) = parent
        {
            return self.computed(p, prop);
        }
        // a side that nothing sets follows its shorthand (`border-top-width`
        // is `border-width`)
        if let Some(short) = rf_markup::family_shorthand(prop)
            && let Some(sa) = self.ctx.lookup_atom(short)
            && let Ok(v) = self.ctx.get(node, sa)
            && let Some(v) = self.part_of(node, short, &value_text(&self.ctx, &v), prop, a)
        {
            return Some(v);
        }
        self.ctx.get(node, a).ok()
    }

    /// The value of `prop` set on `node` or given by the sheets, also when
    /// it comes from its shorthand (`padding-top` from `padding: 2px 10px`).
    /// Not inherited, not the default.
    fn own_value(&self, node: NodeId, prop: &str, a: rf_core::Atom, decls: &[(String, String)]) -> Option<Value> {
        if let Some(v) = self.ctx.get_set(node, a) {
            return Some(v.clone());
        }
        let short = rf_markup::family_shorthand(prop);
        if let Some(s) = short
            && let Some(sa) = self.ctx.lookup_atom(s)
            && let Some(v) = self.ctx.get_set(node, sa)
        {
            return self.part_of(node, s, &value_text(&self.ctx, v), prop, a);
        }
        // (the last one wins: the sheets give a shorthand of the families or
        // its longhands, never both, and put a logical side in cascade
        // order with the physical ones)
        let logical = logical_name(prop);
        let (name, value) = decls.iter().rev().find(|(n, _)| n == prop || Some(n.as_str()) == logical || Some(n.as_str()) == short)?;
        match Some(name.as_str()) == short {
            true => self.part_of(node, name, value, prop, a),
            false => self.ctx.convert(node, a, &Value::from(value.as_str())).ok(),
        }
    }

    /// The value the shorthand `short: text` gives its longhand `prop`.
    fn part_of(&self, node: NodeId, short: &str, text: &str, prop: &str, a: rf_core::Atom) -> Option<Value> {
        let mut found = None;
        rf_markup::expand_shorthand(short, text, &mut |n, v| {
            if n == prop {
                found = Some(v);
            }
        });
        self.ctx.convert(node, a, &Value::from(found?.as_str())).ok()
    }

    /// The text of the shorthand `prop` at `node`, made from its longhands
    /// (see [`Ui::computed_text`]). None if `prop` is no shorthand that
    /// [`rf_markup::serialize_shorthand`] writes, or `node` lacks a longhand.
    fn shorthand_text(&self, node: NodeId, prop: &str, decls: &[(String, String)]) -> Option<String> {
        let l = self.layout(node)?;
        let mut missing = false;
        let text = rf_markup::serialize_shorthand(prop, &mut |n| {
            if let Some(side) = border_side(n, "color") {
                return rgb_text(side_colors(&l.style.paint)[side]);
            }
            match self.computed_in(node, n, decls) {
                Some(v) => css_text(&self.ctx, n, &v),
                None => {
                    missing |= rf_markup::initial_value(n).is_none();
                    String::new()
                }
            }
        })?;
        (!missing).then_some(text)
    }

    /// The declarations the stylesheets give `node` after the cascade, as
    /// (name, value).
    fn sheet_decls(&self, node: NodeId) -> Option<Vec<(String, String)>> {
        let Some(index) = self.style_index.as_ref() else { return Some(Vec::new()) };
        let tables = self.frame.names(&self.ctx);
        let (types, names) = (&tables.types, &tables.atoms);
        let el = El { ctx: &self.ctx, id: node, env: &ElEnv { type_names: types, atom_names: names, states: &self.input.states, containers: &self.frame.containers, vars: &self.frame.vars, generated: self.frame.generated, starting: rf_core::NodeId::NULL, names: None } };
        let parent = self.ctx.node(node)?.parent;
        // (the node's own variables count too: one set in its `style` is not
        // in the sheets, and a value of the sheets may read it)
        let parent_vars = self.frame.vars_of(node).or_else(|| parent.and_then(|p| self.frame.vars_of(p))).map(|v| (**v).clone()).unwrap_or_default();
        let mut decls = Vec::new();
        index.cascade_into(el, self.viewport, &[], &parent_vars, &mut decls);
        Some(decls.into_iter().map(|(n, v, _)| (n.to_string(), v.into_owned())).collect())
    }

    /// The window size of the last update (logical pixels).
    pub fn viewport(&self) -> (f32, f32) {
        self.viewport
    }

    /// A value as `dump_tree` writes it: colors as `#rrggbbaa`, keywords
    /// by name, strings quoted.
    pub fn format_value(&self, value: &Value) -> String {
        crate::frame::fmt_value(&self.ctx, value)
    }

    /// A value that changes whenever the picture would: tree and property
    /// changes, layout, scrolling, hover and focus styles. Tests compare it
    /// before and after a frame to tell whether anything changed.
    pub fn paint_state(&self) -> PaintState {
        self.frame.paint_state(&self.ctx)
    }
}

/// The side (0 top, 1 right, 2 bottom, 3 left) of a physical border
/// longhand like `border-top-color` (`part` "color").
fn border_side(name: &str, part: &str) -> Option<usize> {
    let side = name.strip_prefix("border-")?.strip_suffix(part)?.strip_suffix('-')?;
    ["top", "right", "bottom", "left"].iter().position(|s| *s == side)
}

/// The painted colors of the four sides of the border.
fn side_colors(paint: &rf_core::style::PaintStyle) -> [u32; 4] {
    let all = paint.border_color;
    let deco = paint.deco.as_deref();
    [0, 1, 2, 3].map(|i| deco.and_then(|d| d.sides[i].color).unwrap_or(all))
}

/// The logical name of a physical side, left to right and top to bottom
/// (`padding-inline-start` for `padding-left`).
fn logical_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "margin-top" => "margin-block-start",
        "margin-bottom" => "margin-block-end",
        "margin-left" => "margin-inline-start",
        "margin-right" => "margin-inline-end",
        "padding-top" => "padding-block-start",
        "padding-bottom" => "padding-block-end",
        "padding-left" => "padding-inline-start",
        "padding-right" => "padding-inline-end",
        "top" => "inset-block-start",
        "bottom" => "inset-block-end",
        "left" => "inset-inline-start",
        "right" => "inset-inline-end",
        "border-top-width" => "border-block-start-width",
        "border-bottom-width" => "border-block-end-width",
        "border-left-width" => "border-inline-start-width",
        "border-right-width" => "border-inline-end-width",
        "border-top-style" => "border-block-start-style",
        "border-bottom-style" => "border-block-end-style",
        "border-left-style" => "border-inline-start-style",
        "border-right-style" => "border-inline-end-style",
        "border-top-left-radius" => "border-start-start-radius",
        "border-top-right-radius" => "border-start-end-radius",
        "border-bottom-left-radius" => "border-end-start-radius",
        "border-bottom-right-radius" => "border-end-end-radius",
        _ => return None,
    })
}

/// Can the property of a shorthand hold `text` as it is: one value, or up
/// to four lengths in px (the kind of `padding`)? Else the shorthand is
/// its text (`border-radius: 4px 8px`, `padding: 10% 0px`).
fn fits(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    words.len() == 1 || (words.len() <= 4 && words.iter().all(|w| w.strip_suffix("px").is_some_and(|n| n.parse::<f32>().is_ok())))
}

/// A value as CSS text that [`rf_markup::expand_shorthand`] reads:
/// numbers in px, colors as `#rrggbbaa`.
fn value_text(ctx: &rf_core::Context, v: &Value) -> String {
    match v {
        Value::Edges(e) => e.map(|x| format!("{x}px")).join(" "),
        Value::Float(f) => format!("{}px", *f as f32),
        Value::String(s) => s.to_string(),
        v => crate::frame::fmt_value(ctx, v),
    }
}

/// The properties whose number is a length in px.
const PX_NUMBERS: [&str; 11] = ["gap", "row-gap", "column-gap", "border-width", "border-radius", "outline-width", "outline-offset", "font-size", "column-rule-width", "letter-spacing", "word-spacing"];

/// The value `v` of the property `name` as getComputedStyle writes it:
/// lengths in px, colors as `rgb()`, `font-weight` as a number, times in
/// seconds.
fn css_text(ctx: &rf_core::Context, name: &str, v: &Value) -> String {
    match v {
        Value::Color(c) => rgb_text(*c),
        Value::Float(f) => {
            let f = *f as f32;
            match name {
                "gap" | "row-gap" | "column-gap" | "line-height" if f < 0.0 => "normal".into(),
                _ if PX_NUMBERS.contains(&name) => format!("{f}px"),
                _ => f.to_string(),
            }
        }
        Value::Int(0) if name == "column-count" => "auto".into(),
        Value::Int(i) => i.to_string(),
        Value::Length(l) => l.to_string(),
        Value::Edges(e) => e.map(|x| format!("{x}px")).join(" "),
        Value::Atom(a) => {
            let word = ctx.atom_name(*a).map(|s| s.to_string()).unwrap_or_default();
            match (name, word.as_str()) {
                ("font-weight", "normal") => "400".into(),
                ("font-weight", "bold") => "700".into(),
                _ => word,
            }
        }
        Value::String(s) if s.trim().is_empty() => rf_markup::initial_value(name).unwrap_or("").into(),
        Value::String(s) if name.ends_with("-duration") || name.ends_with("-delay") => s.split(',').map(rf_markup::seconds).collect::<Vec<_>>().join(", "),
        // (a corner: a number is px)
        Value::String(s) if name.ends_with("-radius") => s.split_whitespace().map(|w| if w.parse::<f32>().is_ok() { format!("{w}px") } else { w.to_string() }).collect::<Vec<_>>().join(" "),
        Value::String(s) => s.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null | Value::Node(_) => String::new(),
    }
}

/// A color as getComputedStyle writes it: `rgb(255, 0, 0)`, or
/// `rgba(0, 0, 0, 0.5)` when it is not opaque.
fn rgb_text(c: u32) -> String {
    let (a, r, g, b) = (c >> 24, (c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
    if a == 255 {
        return format!("rgb({r}, {g}, {b})");
    }
    // the shortest alpha that gives the same byte back
    let alpha = (2..=4)
        .map(|places| {
            let scale = 10f32.powi(places);
            (a as f32 / 255.0 * scale).round() / scale
        })
        .find(|x| (x * 255.0).round() as u32 == a)
        .unwrap_or(a as f32 / 255.0);
    format!("rgba({r}, {g}, {b}, {alpha})")
}
