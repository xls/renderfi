//! Parts: what is inside a widget that draws its insides itself, for tools.
//!
//! A native widget (a data grid, a code editor, a node graph) is one node,
//! so an inspector would see one box. The widget can describe what it
//! draws as a tree of *parts* (header cells, rows, keys, ports, wires),
//! each with a rectangle, a state, properties and the CSS variables that
//! style it. Tools show the parts under the widget's node, pick and mark
//! them, and change their properties through the widget.
//!
//! - A native widget describes its parts in [`crate::NativeWidget::inspect`]
//!   and takes changes in [`crate::NativeWidget::set_region`]. By default
//!   the parts are the nodes it gives screen readers
//!   ([`crate::NativeWidget::access`]), so every widget that describes
//!   itself for screen readers can be inspected at once.
//! - A widget made of nodes by app code (the timeline) is a *part host*
//!   ([`Ui::set_region_host`]): its code gives the parts when a tool asks
//!   ([`Ui::regions_wanted`], [`Ui::put_regions`]) and takes the changes
//!   ([`Ui::take_region_edits`]) in its own frame function, where it has the
//!   data it shows.
//!
//! Nothing is made until a tool asks: no part exists while no inspector
//! looks, and no widget is asked for its parts in a frame.
//!
//! # Region ids
//!
//! A part has a kind (`row`, `cell`, `key`) and an id that stays the same
//! while the data stays (a row's index in the data, not in the view). The
//! path of a part is the `kind:id` of each part from the top, joined by
//! `/`: `row:12/cell:3`. Tools name a part by the node id and the path:
//! `4294967338/row:12/cell:3`. A part without an id gets its place among
//! the parts of its kind beside it.
//!
//! # Selectors
//!
//! A part selector picks parts inside a widget, much as CSS picks nodes
//! (see [`RegionSelector`]): `key[layer=2][time=1.5]`, `row:selected cell`,
//! `node#3 > port[name=out]`. Tools join a node selector and a part
//! selector with `>>`: `timeline >> key[time=12]`.

use crate::{NodeId, Rect, Ui, Value};
use std::fmt::Write as _;

/// The states of a part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RegionState {
    pub selected: bool,
    pub hover: bool,
    pub focused: bool,
    pub disabled: bool,
}

impl RegionState {
    /// The states that are on, as words.
    pub fn words(&self) -> impl Iterator<Item = &'static str> {
        [(self.selected, "selected"), (self.hover, "hover"), (self.focused, "focused"), (self.disabled, "disabled")].into_iter().filter(|(on, _)| *on).map(|(_, w)| w)
    }

    fn has(&self, word: &str) -> Option<bool> {
        Some(match word {
            "selected" => self.selected,
            "hover" => self.hover,
            "focused" | "focus" => self.focused,
            "disabled" => self.disabled,
            "enabled" => !self.disabled,
            _ => return None,
        })
    }
}

/// One property of a part: a keyframe's time, a cell's text, a lane's mute.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionProp {
    pub name: String,
    pub value: Value,
    /// A tool may change it ([`Ui::set_region_property`]).
    pub editable: bool,
    /// The words a text value may be (an ease: linear, bezier, hold).
    pub choices: Vec<String>,
    /// Set through the accessibility node's number (`Event::AccessSetValue`).
    pub(crate) by_access: u64,
}

impl RegionProp {
    /// The type as tools name it: bool, number, text, color, choice.
    pub fn type_name(&self) -> &'static str {
        match &self.value {
            _ if !self.choices.is_empty() => "choice",
            Value::Bool(_) => "bool",
            Value::Int(_) | Value::Float(_) | Value::Length(_) => "number",
            Value::Color(_) => "color",
            Value::Node(_) => "node",
            _ => "text",
        }
    }
}

/// A part inside a widget. See the module docs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Region {
    /// What it is: the name of the skin part where there is one (`row`,
    /// `cell`, `header`, `key`, `lane`, `port`, `wire`, `gutter`, `line`,
    /// `caret`, `selection`, `thumb`...).
    pub kind: String,
    /// Names the part among the parts of its kind beside it.
    pub id: String,
    /// What a person reads: a column's title, a layer's name.
    pub label: String,
    /// Where it is. From [`Ui::parts`]: window coordinates (logical
    /// pixels, scrolled and transformed like the widget).
    pub rect: Rect,
    pub state: RegionState,
    pub props: Vec<RegionProp>,
    /// The CSS variables that style it: name and value at the node.
    pub vars: Vec<(String, String)>,
    /// The id of the matching accessibility node of the widget (0: none).
    pub access: u64,
    pub children: Vec<Region>,
    /// Real nodes inside the widget that belong to this part
    /// ([`InspectBuilder::node`]): a dropdown in a row, the widget of a
    /// template cell. Tools show them under the part, and a pick on one
    /// of them gets the node, not the part ([`Ui::pick_at`]).
    pub nodes: Vec<NodeId>,
}

impl Region {
    /// `kind:id`, the part's piece of a path.
    pub fn key(&self) -> String {
        format!("{}:{}", self.kind, self.id)
    }

    /// A property by name.
    pub fn prop(&self, name: &str) -> Option<&RegionProp> {
        self.props.iter().find(|p| p.name == name)
    }

    /// The part at `path` (`row:3/cell:2`) in a list of parts.
    pub fn find<'a>(parts: &'a [Region], path: &str) -> Option<&'a Region> {
        let mut list = parts;
        let mut found = None;
        for piece in path.split('/').filter(|p| !p.is_empty()) {
            let (kind, id) = piece.split_once(':')?;
            let p = list.iter().find(|p| p.kind == kind && p.id == id)?;
            list = &p.children;
            found = Some(p);
        }
        found
    }

    /// Every part in tree order with its path.
    pub fn walk<'a>(parts: &'a [Region], prefix: &str, f: &mut impl FnMut(&str, &'a Region)) {
        for p in parts {
            let path = if prefix.is_empty() { p.key() } else { format!("{prefix}/{}", p.key()) };
            f(&path, p);
            Region::walk(&p.children, &path, f);
        }
    }

    /// The path of the deepest part at a point (among equals, the last drawn wins).
    pub fn at(parts: &[Region], x: f32, y: f32) -> Option<String> {
        fn inside(r: &Rect, x: f32, y: f32) -> bool {
            x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height
        }
        // A part inside any of the siblings first: the box of a later
        // sibling (a series around its points) must not hide the points
        // of an earlier one. Then the siblings themselves.
        for p in parts.iter().rev() {
            if let Some(deeper) = Region::at(&p.children, x, y) {
                return Some(format!("{}/{deeper}", p.key()));
            }
        }
        parts.iter().rev().find(|p| inside(&p.rect, x, y)).map(Region::key)
    }

    /// The path of the part that holds the real node `node` in its
    /// [`Region::nodes`].
    pub fn holding(parts: &[Region], node: NodeId) -> Option<String> {
        let mut found = None;
        Region::walk(parts, "", &mut |path, p| {
            if found.is_none() && p.nodes.contains(&node) {
                found = Some(path.to_string());
            }
        });
        found
    }

    fn move_by(&mut self, map: &impl Fn(Rect) -> Rect) {
        self.rect = map(self.rect);
        for c in &mut self.children {
            c.move_by(map);
        }
    }
}

/// The path of a part as [`crate::NativeWidget::set_region`] gets it:
/// `row:12/cell:3`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionPath(Vec<(String, String)>);

impl RegionPath {
    /// Read a path (`row:12/cell:3`). `None`: a piece has no `:`.
    pub fn parse(text: &str) -> Option<RegionPath> {
        text.split('/').filter(|p| !p.is_empty()).map(|p| p.split_once(':').map(|(k, i)| (k.to_string(), i.to_string()))).collect::<Option<Vec<_>>>().map(RegionPath)
    }

    /// The (kind, id) pieces from the top.
    pub fn pieces(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, i)| (k.as_str(), i.as_str()))
    }

    /// The kind of the part itself (the last piece).
    pub fn kind(&self) -> &str {
        self.0.last().map_or("", |(k, _)| k)
    }

    /// The id of the first piece of this kind: `path.id("cell")`.
    pub fn id(&self, kind: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == kind).map(|(_, i)| i.as_str())
    }

    /// The id of the first piece of this kind as a number.
    pub fn index(&self, kind: &str) -> Option<usize> {
        self.id(kind)?.parse().ok()
    }
}

impl std::fmt::Display for RegionPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (n, (k, i)) in self.0.iter().enumerate() {
            if n > 0 {
                f.write_char('/')?;
            }
            write!(f, "{k}:{i}")?;
        }
        Ok(())
    }
}

/// A change a tool asked a part host for ([`Ui::take_region_edits`]).
#[derive(Clone, Debug, PartialEq)]
pub struct RegionEdit {
    pub path: RegionPath,
    pub name: String,
    /// The new value, of the property's type.
    pub value: Value,
}

/// `/` and `:` divide paths: they become `_` in kinds and ids.
fn clean(text: &str) -> String {
    text.chars().map(|c| if c == '/' || c == ':' { '_' } else { c }).collect()
}

/// Builds the parts of a widget: `begin` a part, add what it has, `end`
/// it. Parts begun before `end` are inside it. Rectangles are local to
/// the widget's content box, as for painting (a part host gives window
/// rectangles: [`Ui::put_regions`]).
///
/// ```ignore
/// b.begin("row", row_index, row_rect);
/// b.selected(selected);
/// b.var("--rf-grid-row-height");
///     b.begin("cell", col, cell_rect);
///     b.edit("value", text.as_str());
///     b.end();
/// b.end();
/// ```
pub struct InspectBuilder<'a> {
    vars: Option<&'a rf_markup::Vars>,
    open: Vec<Region>,
    done: Vec<Region>,
}

impl<'a> InspectBuilder<'a> {
    pub(crate) fn new(vars: Option<&'a rf_markup::Vars>) -> InspectBuilder<'a> {
        InspectBuilder { vars, open: Vec::new(), done: Vec::new() }
    }

    /// Start a part. `id` names it among the parts of its kind beside it
    /// (empty: its place among them).
    pub fn begin(&mut self, kind: &str, id: impl std::fmt::Display, rect: Rect) {
        self.open.push(Region { kind: clean(kind), id: clean(&id.to_string()), rect, ..Region::default() });
    }

    fn top(&mut self) -> Option<&mut Region> {
        self.open.last_mut()
    }

    /// What a person reads for the part begun last.
    pub fn label(&mut self, label: &str) {
        if let Some(p) = self.top() {
            p.label = label.to_string();
        }
    }

    pub fn selected(&mut self, on: bool) {
        if let Some(p) = self.top() {
            p.state.selected = on;
        }
    }

    pub fn hover(&mut self, on: bool) {
        if let Some(p) = self.top() {
            p.state.hover = on;
        }
    }

    pub fn focused(&mut self, on: bool) {
        if let Some(p) = self.top() {
            p.state.focused = on;
        }
    }

    pub fn disabled(&mut self, on: bool) {
        if let Some(p) = self.top() {
            p.state.disabled = on;
        }
    }

    fn push(&mut self, name: &str, value: Value, editable: bool, choices: &[&str]) {
        if let Some(p) = self.top() {
            p.props.push(RegionProp { name: name.to_string(), value, editable, choices: choices.iter().map(|c| c.to_string()).collect(), by_access: 0 });
        }
    }

    /// A property tools show but cannot change.
    pub fn prop(&mut self, name: &str, value: impl Into<Value>) {
        self.push(name, value.into(), false, &[]);
    }

    /// A property tools may change: the widget's `set_region` gets the
    /// change, with a value of the same type.
    pub fn edit(&mut self, name: &str, value: impl Into<Value>) {
        self.push(name, value.into(), true, &[]);
    }

    /// A property that is one of some words (an ease: linear, bezier, hold).
    pub fn choice(&mut self, name: &str, value: &str, choices: &[&str], editable: bool) {
        self.push(name, Value::from(value), editable, choices);
    }

    /// A CSS variable that styles the part, with its value at the node.
    /// A variable that is not set at the node is left out.
    pub fn var(&mut self, name: &str) {
        let Some(value) = self.vars.and_then(|v| v.get(name)).cloned() else { return };
        self.var_value(name, &value);
    }

    /// Several CSS variables at once ([`InspectBuilder::var`]).
    pub fn vars(&mut self, names: &[&str]) {
        for n in names {
            self.var(n);
        }
    }

    /// A CSS variable with a value given by the widget (a part host that
    /// has no node to read it at).
    pub fn var_value(&mut self, name: &str, value: &str) {
        if let Some(p) = self.top()
            && !p.vars.iter().any(|(n, _)| n == name)
        {
            p.vars.push((name.to_string(), value.to_string()));
        }
    }

    /// The real node `node` belongs to the part begun last: a dropdown or a
    /// checkbox in a row, the widget of a template cell. The node must be
    /// inside the widget's node (others are left out). Tools show it under
    /// the part, and a pick on it gets the node, not the part.
    pub fn node(&mut self, node: NodeId) {
        if let Some(p) = self.top()
            && !p.nodes.contains(&node)
        {
            p.nodes.push(node);
        }
    }

    /// The part begun last is the accessibility node `id` of the widget.
    pub fn access(&mut self, id: u64) {
        if let Some(p) = self.top() {
            p.access = id;
        }
    }

    /// Finish the part begun last.
    pub fn end(&mut self) {
        let Some(mut p) = self.open.pop() else { return };
        let list = match self.open.last_mut() {
            Some(parent) => &mut parent.children,
            None => &mut self.done,
        };
        if p.id.is_empty() {
            p.id = list.iter().filter(|q| q.kind == p.kind).count().to_string();
        }
        list.push(p);
    }

    /// The parts that the accessibility nodes describe (the default of
    /// [`crate::NativeWidget::inspect`]). Bounds must be local.
    pub fn add_access(&mut self, nodes: &[crate::AccessNode]) {
        for a in nodes {
            // a real node over the widget (the widget of a template cell)
            if a.role == crate::native::EMBED {
                self.node(a.node);
                continue;
            }
            let kind = match a.role.as_str() {
                "columnheader" | "rowheader" => "header",
                "gridcell" => "cell",
                "scrollbar" => "scrollbar",
                r => r,
            };
            let id = if a.virtual_id != 0 { a.virtual_id.to_string() } else { String::new() };
            self.begin(kind, &id, a.bounds);
            self.label(&a.name);
            self.access(a.virtual_id);
            if let Some(p) = self.top() {
                p.state = RegionState { selected: a.selected, hover: false, focused: a.focused, disabled: a.disabled };
            }
            if let Some(v) = &a.value {
                self.prop("value", v.as_str());
            }
            if let Some(c) = a.checked {
                self.prop("checked", c);
            }
            if let Some(r) = a.table.row {
                self.prop("row", r as i64);
            }
            if let Some(c) = a.table.col {
                self.prop("column", c as i64);
            }
            if let Some(r) = a.range {
                let id = a.virtual_id;
                if let Some(p) = self.top() {
                    p.props.push(RegionProp { name: "position".into(), value: Value::Float(r.value), editable: id != 0, choices: Vec::new(), by_access: id });
                }
                self.prop("min", r.min);
                self.prop("max", r.max);
            }
            self.add_access(&a.children);
            self.end();
        }
    }

    pub(crate) fn finish(mut self) -> Vec<Region> {
        while !self.open.is_empty() {
            self.end();
        }
        self.done
    }
}

// ---- selectors ---------------------------------------------------------------

/// How an attribute test compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    /// `[name]`: the property is there.
    Has,
    Eq,
    Ne,
    /// `~=`: contains.
    Contains,
    Starts,
    Ends,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug, PartialEq)]
struct Test {
    name: String,
    op: Op,
    value: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Compound {
    /// `None`: any kind (`*`).
    kind: Option<String>,
    id: Option<String>,
    tests: Vec<Test>,
    /// States that must be on (`:selected`) or off (`:not-selected`).
    states: Vec<(String, bool)>,
}

/// A selector of parts inside a widget:
///
/// ```text
/// key                      every part of kind key
/// key#12                   the key with the id 12
/// *[label=Position]        any part whose label is Position
/// key[time=1.5]            a property's value (numbers compare as numbers)
/// key[time>=10][time<20]   = != < <= > >=, ~= (contains), ^= (starts), $= (ends)
/// key[value]               the property is there
/// row:selected             a state: selected, hover, focused, disabled, enabled;
///                          :not-selected and so on for the state off
/// lane[layer=2] key        a key somewhere inside the lane
/// node#3 > port            a port right inside the node
/// ```
///
/// The names in `[...]` are property names, and also `id`, `label` and
/// `kind`. A value may be quoted (`[label="Scale X"]`).
#[derive(Clone, Debug, PartialEq)]
pub struct RegionSelector {
    /// The compounds from the left, each with "right inside the one
    /// before" (`>`) or "somewhere inside" (a space).
    steps: Vec<(Compound, bool)>,
}

impl RegionSelector {
    pub fn parse(text: &str) -> Result<RegionSelector, String> {
        let mut steps = Vec::new();
        let chars: Vec<char> = text.trim().chars().collect();
        let mut i = 0;
        let mut child = false;
        while i < chars.len() {
            if chars[i].is_whitespace() {
                i += 1;
                continue;
            }
            if chars[i] == '>' {
                if steps.is_empty() || child {
                    return Err(format!("part selector '{text}': '>' needs a part on each side"));
                }
                child = true;
                i += 1;
                continue;
            }
            let (c, next) = compound(&chars, i).map_err(|e| format!("part selector '{text}': {e}"))?;
            steps.push((c, child));
            child = false;
            i = next;
        }
        if steps.is_empty() || child {
            return Err(format!("part selector '{text}': no part is named"));
        }
        Ok(RegionSelector { steps })
    }

    /// The paths of the parts that match, in tree order.
    pub fn select(&self, parts: &[Region]) -> Vec<String> {
        let mut out = Vec::new();
        let mut chain: Vec<&Region> = Vec::new();
        self.walk(parts, "", &mut chain, &mut out);
        out
    }

    fn walk<'a>(&self, parts: &'a [Region], prefix: &str, chain: &mut Vec<&'a Region>, out: &mut Vec<String>) {
        for p in parts {
            let path = if prefix.is_empty() { p.key() } else { format!("{prefix}/{}", p.key()) };
            chain.push(p);
            if self.matches(chain) {
                out.push(path.clone());
            }
            self.walk(&p.children, &path, chain, out);
            chain.pop();
        }
    }

    /// Does the last part of `chain` (the parts from the top down to it) match?
    fn matches(&self, chain: &[&Region]) -> bool {
        fn back(steps: &[(Compound, bool)], chain: &[&Region]) -> bool {
            let Some(((c, child), rest)) = steps.split_last() else { return true };
            let Some((last, above)) = chain.split_last() else { return false };
            if !c.matches(last) {
                return false;
            }
            if rest.is_empty() {
                return true;
            }
            if *child {
                return back(rest, above);
            }
            (0..above.len()).rev().any(|k| back(rest, &above[..=k]))
        }
        // the first step's "child" flag says nothing: it may be anywhere
        back(&self.steps, chain)
    }
}

impl std::fmt::Display for RegionSelector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (n, (c, child)) in self.steps.iter().enumerate() {
            if n > 0 {
                f.write_str(if *child { " > " } else { " " })?;
            }
            f.write_str(c.kind.as_deref().unwrap_or("*"))?;
            if let Some(id) = &c.id {
                write!(f, "#{id}")?;
            }
            for t in &c.tests {
                let op = match t.op {
                    Op::Has => "",
                    Op::Eq => "=",
                    Op::Ne => "!=",
                    Op::Contains => "~=",
                    Op::Starts => "^=",
                    Op::Ends => "$=",
                    Op::Lt => "<",
                    Op::Le => "<=",
                    Op::Gt => ">",
                    Op::Ge => ">=",
                };
                if t.op == Op::Has { write!(f, "[{}]", t.name)? } else { write!(f, "[{}{op}{:?}]", t.name, t.value)? }
            }
            for (s, on) in &c.states {
                write!(f, ":{}{s}", if *on { "" } else { "not-" })?;
            }
        }
        Ok(())
    }
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | '.')
}

/// One compound from `i`: the compound and where the text goes on.
fn compound(chars: &[char], mut i: usize) -> Result<(Compound, usize), String> {
    let word = |i: &mut usize| {
        let start = *i;
        while *i < chars.len() && is_name(chars[*i]) {
            *i += 1;
        }
        chars[start..*i].iter().collect::<String>()
    };
    let mut c = Compound::default();
    if chars[i] == '*' {
        i += 1;
    } else if is_name(chars[i]) {
        c.kind = Some(word(&mut i));
    }
    while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '>' {
        match chars[i] {
            '#' => {
                i += 1;
                c.id = Some(word(&mut i));
            }
            ':' => {
                i += 1;
                let w = word(&mut i);
                let (state, on) = match w.strip_prefix("not-") {
                    Some(s) => (s.to_string(), false),
                    None => (w, true),
                };
                if RegionState::default().has(&state).is_none() {
                    return Err(format!("no state ':{state}' (selected, hover, focused, disabled, enabled)"));
                }
                c.states.push((state, on));
            }
            '[' => {
                i += 1;
                let name = word(&mut i);
                if name.is_empty() {
                    return Err("a '[' with no name".into());
                }
                let ops = [("!=", Op::Ne), ("~=", Op::Contains), ("^=", Op::Starts), ("$=", Op::Ends), ("<=", Op::Le), (">=", Op::Ge), ("=", Op::Eq), ("<", Op::Lt), (">", Op::Gt)];
                let rest: String = chars[i..chars.len().min(i + 2)].iter().collect();
                let (op, len) = ops.iter().find(|(s, _)| rest.starts_with(s)).map_or((Op::Has, 0), |(s, op)| (*op, s.len()));
                i += len;
                let mut value = String::new();
                if op != Op::Has {
                    if i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                        let q = chars[i];
                        i += 1;
                        while i < chars.len() && chars[i] != q {
                            value.push(chars[i]);
                            i += 1;
                        }
                        i += 1;
                    } else {
                        while i < chars.len() && chars[i] != ']' {
                            value.push(chars[i]);
                            i += 1;
                        }
                        value = value.trim().to_string();
                    }
                }
                if chars.get(i) != Some(&']') {
                    return Err(format!("'[{name}' has no ']'"));
                }
                i += 1;
                c.tests.push(Test { name, op, value });
            }
            other => return Err(format!("'{other}' is not understood here")),
        }
    }
    Ok((c, i))
}

impl Compound {
    fn matches(&self, p: &Region) -> bool {
        if self.kind.as_ref().is_some_and(|k| *k != p.kind) || self.id.as_ref().is_some_and(|i| *i != p.id) {
            return false;
        }
        if !self.states.iter().all(|(s, on)| p.state.has(s) == Some(*on)) {
            return false;
        }
        self.tests.iter().all(|t| {
            let value = match t.name.as_str() {
                "id" => Some(Value::from(p.id.as_str())),
                "label" => Some(Value::from(p.label.as_str())),
                "kind" => Some(Value::from(p.kind.as_str())),
                name => p.prop(name).map(|q| q.value.clone()),
            };
            match value {
                None => t.op == Op::Ne,
                Some(v) => test(t, &v),
            }
        })
    }
}

/// A value as text, for selectors and tools.
pub fn value_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => {
            let s = format!("{f:.4}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
        Value::String(s) => s.to_string(),
        Value::Color(c) => format!("#{:06x}{:02x}", c & 0xFF_FFFF, c >> 24),
        Value::Length(l) => l.value.to_string(),
        Value::Node(n) => n.0.to_string(),
        other => format!("{other:?}"),
    }
}

fn test(t: &Test, v: &Value) -> bool {
    let text = value_text(v);
    let num = |s: &str| s.trim().parse::<f64>().ok();
    // numbers compare as numbers: 1.5 is 1.50
    let ord = match (v.as_f32().map(f64::from).or_else(|| num(&text)), num(&t.value)) {
        (Some(a), Some(b)) => a.partial_cmp(&b),
        _ => Some(text.as_str().cmp(t.value.as_str())),
    };
    let close = match (v.as_f32().map(f64::from).or_else(|| num(&text)), num(&t.value)) {
        (Some(a), Some(b)) => (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0),
        _ => text == t.value,
    };
    use std::cmp::Ordering::*;
    match t.op {
        Op::Has => true,
        Op::Eq => close,
        Op::Ne => !close,
        Op::Contains => text.to_lowercase().contains(&t.value.to_lowercase()),
        Op::Starts => text.starts_with(&t.value),
        Op::Ends => text.ends_with(&t.value),
        Op::Lt => ord == Some(Less),
        Op::Le => close || ord == Some(Less),
        Op::Gt => ord == Some(Greater),
        Op::Ge => close || ord == Some(Greater),
    }
}

/// Bring a value a tool gave (often text) to the type of `prop`.
pub(crate) fn coerce(prop: &RegionProp, value: Value) -> Result<Value, String> {
    let bad = |what: &str| Err(format!("{}: {what}", prop.name));
    let text = value.as_str().map(str::trim);
    Ok(match (&prop.value, value.clone()) {
        (_, v) if !prop.choices.is_empty() => {
            let w = value_text(&v);
            if !prop.choices.contains(&w) {
                return bad(&format!("'{w}' is not one of {}", prop.choices.join(", ")));
            }
            Value::from(w.as_str())
        }
        (Value::Bool(_), Value::Bool(b)) => Value::Bool(b),
        (Value::Bool(_), _) => match text {
            Some("true" | "on" | "1" | "yes") => Value::Bool(true),
            Some("false" | "off" | "0" | "no") => Value::Bool(false),
            _ => return bad("give true or false"),
        },
        (Value::Int(_), v) => match v.as_f32().map(f64::from).or_else(|| text.and_then(|t| t.parse().ok())) {
            Some(n) => Value::Int(n.round() as i64),
            None => return bad("give a number"),
        },
        (Value::Float(_) | Value::Length(_), v) => match v.as_f32().map(f64::from).or_else(|| text.and_then(|t| t.parse().ok())) {
            Some(n) if n.is_finite() => Value::Float(match v {
                Value::Float(f) => f,
                _ => n,
            }),
            _ => return bad("give a number"),
        },
        (Value::Color(_), Value::Color(c)) => Value::Color(c),
        (Value::Color(_), _) => match text.and_then(rf_core::value::parse_color) {
            Some(c) => Value::Color(c),
            None => return bad("give a color"),
        },
        (_, Value::String(s)) => Value::String(s),
        (_, v) => Value::from(value_text(&v).as_str()),
    })
}

// ---- the Ui side ----------------------------------------------------------------

/// What the tools keep for part hosts (in `ToolState`).
#[derive(Default)]
pub(crate) struct Hosts {
    hosts: rf_util::FastMap<NodeId, Host>,
    /// Grows when a host gives new parts.
    pub(crate) version: u64,
}

#[derive(Default)]
struct Host {
    /// A tool asked for the parts since they were last given.
    wanted: bool,
    parts: Option<std::sync::Arc<Vec<Region>>>,
    edits: Vec<RegionEdit>,
}

/// What is at a point for tools ([`Ui::pick_at`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
    /// A real node.
    Node(NodeId),
    /// A part: the node with the parts and the part's path.
    Region(NodeId, String),
}

/// What came of [`Ui::set_region_property`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionSet {
    /// The widget changed the part.
    Done,
    /// A part host gets the change at its next frame.
    Queued,
}

impl Ui {
    /// Make `node` a part host, or not: its parts come from app code
    /// (see the module docs), not from a native widget.
    pub fn set_region_host(&mut self, node: NodeId, on: bool) {
        let hosts = self.tools.hosts.get_mut();
        if on {
            hosts.hosts.entry(node).or_default();
        } else {
            hosts.hosts.remove(&node);
        }
    }

    /// True when a tool asked the part host `node` for its parts: give
    /// them with [`Ui::put_regions`]. Cheap: call it every frame.
    pub fn regions_wanted(&self, node: NodeId) -> bool {
        let hosts = self.tools.hosts.borrow();
        !hosts.hosts.is_empty() && hosts.hosts.get(&node).is_some_and(|h| h.wanted)
    }

    /// Give the parts of the part host `node`: `build` gets the UI to read
    /// and the builder. Rectangles are window coordinates
    /// (`Ui::screen_rect` of the nodes the host made). CSS variables given
    /// with [`InspectBuilder::var`] are read at `node`.
    pub fn put_regions(&mut self, node: NodeId, build: impl FnOnce(&Ui, &mut InspectBuilder)) {
        let parts = {
            let ui: &Ui = self;
            let mut b = InspectBuilder::new(ui.frame.vars_of(node).map(|v| &**v));
            build(ui, &mut b);
            b.finish()
        };
        let hosts = self.tools.hosts.get_mut();
        let host = hosts.hosts.entry(node).or_default();
        host.wanted = false;
        // (tools look again only when something changed)
        if host.parts.as_deref() != Some(&parts) {
            host.parts = Some(std::sync::Arc::new(parts));
            hosts.version += 1;
        }
    }

    /// The changes tools asked the part host `node` for, oldest first.
    /// Cheap when there are none: call it every frame.
    pub fn take_region_edits(&mut self, node: NodeId) -> Vec<RegionEdit> {
        let hosts = self.tools.hosts.get_mut();
        match hosts.hosts.get_mut(&node) {
            Some(h) if !h.edits.is_empty() => std::mem::take(&mut h.edits),
            _ => Vec::new(),
        }
    }

    /// Grows whenever a part host gives new parts (tools compare it).
    pub fn regions_version(&self) -> u64 {
        self.tools.hosts.borrow().version
    }

    /// True when `node` has parts for tools: a native widget, or a part host.
    pub fn has_regions(&self, node: NodeId) -> bool {
        self.is_native(node) || self.tools.hosts.borrow().hosts.contains_key(&node)
    }

    /// The parts inside `node`, in window coordinates. Built now for a
    /// native widget. A part host gives the ones of its last frame (and
    /// is asked for new ones); `None` until it gave any, or for a node
    /// without parts.
    pub fn regions(&self, node: NodeId) -> Option<std::sync::Arc<Vec<Region>>> {
        if self.is_native(node) {
            return self.native_regions(node).map(std::sync::Arc::new);
        }
        let mut hosts = self.tools.hosts.borrow_mut();
        let host = hosts.hosts.get_mut(&node)?;
        host.wanted = true;
        host.parts.clone()
    }

    /// Like [`Ui::parts`], but a part host is not asked for new parts.
    pub fn cached_regions(&self, node: NodeId) -> Option<std::sync::Arc<Vec<Region>>> {
        if self.is_native(node) {
            return self.native_regions(node).map(std::sync::Arc::new);
        }
        self.tools.hosts.borrow().hosts.get(&node)?.parts.clone()
    }

    /// True while a part host was asked for parts and did not give them yet.
    pub fn regions_pending(&self, node: NodeId) -> bool {
        self.tools.hosts.borrow().hosts.get(&node).is_some_and(|h| h.wanted)
    }

    /// Change a property of a part (`path` as in [`Region`]). The value is
    /// brought to the property's type first (text "1.5" for a number).
    /// A native widget changes it now through
    /// [`crate::NativeWidget::set_region`]; a part host gets it at its next
    /// frame ([`Ui::take_region_edits`]).
    pub fn set_region_property(&mut self, node: NodeId, path: &str, name: &str, value: Value) -> Result<RegionSet, String> {
        let parsed = RegionPath::parse(path).ok_or_else(|| format!("'{path}' is not a part path (kind:id/kind:id)"))?;
        let parts = self.regions(node).ok_or("the node has no parts (it is not a native widget or a part host)")?;
        let part = Region::find(&parts, path).ok_or_else(|| format!("no part '{path}'"))?;
        let prop = part.prop(name).ok_or_else(|| format!("the part '{path}' has no property '{name}'"))?;
        if !prop.editable {
            return Err(format!("the property '{name}' of '{path}' cannot be changed"));
        }
        let value = coerce(prop, value)?;
        if prop.by_access != 0 {
            let n = value.as_f32().unwrap_or(0.0) as f64;
            self.native_set_value(node, prop.by_access, n);
            return Ok(RegionSet::Done);
        }
        if self.is_native(node) {
            return self.native_set_region(node, &parsed, name, &value).map(|_| RegionSet::Done);
        }
        let hosts = self.tools.hosts.get_mut();
        let host = hosts.hosts.get_mut(&node).ok_or("the node has no parts")?;
        host.edits.push(RegionEdit { path: parsed, name: name.to_string(), value });
        Ok(RegionSet::Queued)
    }

    /// The path of the deepest part of `node` at a window point.
    pub fn region_at(&self, node: NodeId, x: f32, y: f32) -> Option<String> {
        Region::at(&self.regions(node)?, x, y)
    }

    /// The deepest thing at a window point, for tools (an inspector's
    /// pick, `DOM.getNodeForLocation`): a node, or a part of a node. A
    /// node with parts is asked for new ones (as [`Ui::parts`]).
    ///
    /// Real nodes and parts are compared by what is inside what:
    ///
    /// - Outside of nodes with parts, it is the node at the point
    ///   ([`Ui::node_at`]).
    /// - On the node with parts itself (none of its child nodes is
    ///   there), it is the deepest part at the point.
    /// - On a child node of a native widget, it is the node: the widget
    ///   paints its parts under its child nodes.
    /// - On a real node inside a part host (a dropdown in a timeline row),
    ///   what the parts say comes first: when a part holds the node or a
    ///   node around it ([`InspectBuilder::node`]), the node is inside that
    ///   part, and only a smaller part inside that part can win over it.
    ///   Else the rectangles decide: the deepest part at the point wins
    ///   when it is not larger than the node (a part drawn on the node, or
    ///   the part that is the node), and the node wins when it is smaller
    ///   (a widget inside a row).
    pub fn pick_at(&self, x: f32, y: f32) -> Option<Picked> {
        self.pick_at_with(x, y, &mut |n| self.regions(n))
    }

    /// [`Ui::pick_at`] with the parts of a node from `parts` (for a tool
    /// that keeps them its own way).
    pub fn pick_at_with(&self, x: f32, y: f32, parts: &mut dyn FnMut(NodeId) -> Option<std::sync::Arc<Vec<Region>>>) -> Option<Picked> {
        let at = self.node_at(x, y)?;
        let parent = |n: NodeId| self.ctx.node(n).and_then(|n| n.parent);
        // the nearest node with parts at or above the node at the point
        let mut host = Some(at);
        while let Some(h) = host.filter(|&h| !self.has_regions(h)) {
            host = parent(h);
        }
        let node = Some(Picked::Node(at));
        let Some(host) = host.filter(|&h| h == at || !self.is_native(h)) else { return node };
        let Some(list) = parts(host) else { return node };
        if at == host {
            return Region::at(&list, x, y).map(|path| Picked::Region(host, path)).or(node);
        }
        // a part holds the node or a node around it: only the parts inside that one compete
        let mut holder = None;
        let mut cur = Some(at);
        while let Some(n) = cur.filter(|&n| n != host && holder.is_none()) {
            holder = Region::holding(&list, n);
            cur = parent(n);
        }
        let path = match &holder {
            Some(o) => Region::find(&list, o).and_then(|p| Region::at(&p.children, x, y)).map(|sub| format!("{o}/{sub}")),
            None => Region::at(&list, x, y),
        };
        let Some(path) = path else { return node };
        let (Some(part), Some(rect)) = (Region::find(&list, &path), self.screen_rect(at)) else { return node };
        let area = |r: Rect| r.width.max(0.0) * r.height.max(0.0);
        // (a hair of slack: a part made from the node's own rectangle is as large)
        if area(part.rect) <= area(rect) + 0.5 { Some(Picked::Region(host, path)) } else { node }
    }

    /// The part that holds the real node `node` ([`InspectBuilder::node`]):
    /// the node with the parts and the part's path. Looks in the parts the
    /// nodes around `node` gave last (a part host is not asked).
    pub fn region_holding(&self, node: NodeId) -> Option<(NodeId, String)> {
        let mut cur = self.ctx.node(node).and_then(|n| n.parent);
        while let Some(h) = cur {
            if self.has_regions(h)
                && let Some(path) = self.cached_regions(h).and_then(|list| Region::holding(&list, node))
            {
                return Some((h, path));
            }
            cur = self.ctx.node(h).and_then(|n| n.parent);
        }
        None
    }

    /// The parts that `selector` finds: a node selector, `>>`, and a part
    /// selector (`timeline >> key[time=12]`), or only a part selector to
    /// look in every node with parts. Returns the node and the part path.
    pub fn select_regions(&self, selector: &str) -> Result<Vec<(NodeId, String)>, String> {
        let (nodes, parts) = match selector.split_once(">>") {
            Some((n, p)) => (Some(n.trim()), p.trim()),
            None => (None, selector.trim()),
        };
        let sel = RegionSelector::parse(parts)?;
        let hosts: Vec<NodeId> = match nodes {
            Some(n) => self.select(n).map_err(|d| format!("selector '{n}': {}", d.message))?,
            None => self.ctx.tree().iter().map(|n| n.id).filter(|n| self.has_regions(*n)).collect(),
        };
        let mut out = Vec::new();
        for node in hosts.into_iter().filter(|n| self.has_regions(*n)) {
            if let Some(list) = self.regions(node) {
                out.extend(sel.select(&list).into_iter().map(|p| (node, p)));
            }
        }
        Ok(out)
    }

    /// Mark a part in the app's picture (an outline and a label with its
    /// kind and size), as [`Ui::set_highlight`] marks a node.
    pub fn highlight_region(&mut self, node: NodeId, rect: Rect, label: &str) {
        let look = crate::Highlight { node, box_model: false, label: true, layout: false, part: Some(rect) };
        let same = self.frame.highlight.as_ref().is_some_and(|d| d.look == Some(look) && d.label.as_deref() == Some(label));
        if !same {
            self.frame.highlight = Some(crate::frame::DebugOverlay { node: Some(node), font_set: self.font_set, fonts: Some(self.fonts.clone()), look: Some(look), label: Some(label.to_string()) });
            self.frame.repaint();
        }
    }

    /// Place the parts a native widget gave (local) on screen.
    pub(crate) fn place_regions(parts: &mut [Region], map: &impl Fn(Rect) -> Rect) {
        for p in parts {
            p.move_by(map);
        }
    }
}

/// One line per part, indented: `kind#id "label" [x y w h] states`. For
/// tests and the command-line tool.
pub fn regions_text(parts: &[Region]) -> String {
    fn lines(parts: &[Region], depth: usize, out: &mut String) {
        for p in parts {
            let _ = write!(out, "{}{}#{}", "  ".repeat(depth), p.kind, p.id);
            if !p.label.is_empty() {
                let _ = write!(out, " {:?}", p.label);
            }
            let r = p.rect;
            let _ = write!(out, " [{} {} {}x{}]", r.x.round(), r.y.round(), r.width.round(), r.height.round());
            for w in p.state.words() {
                let _ = write!(out, " :{w}");
            }
            out.push('\n');
            lines(&p.children, depth + 1, out);
        }
    }
    let mut out = String::new();
    lines(parts, 0, &mut out);
    out
}

#[cfg(test)]
#[path = "regions_tests.rs"]
mod tests;
