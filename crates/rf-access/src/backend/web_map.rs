//! What the web page's copy of the tree says for a node, and the edits
//! that keep the copy in step with the snapshots. No JavaScript here, so it
//! is tested on every OS; `web.rs` only moves the edits to the page and the
//! page's events back, and `web/renderfi.js` applies the edits to the DOM.
//!
//! # The copy
//!
//! Each node is one element in a layer over the canvas, nested as the
//! tree is, with its ARIA role and attributes, absolutely placed where the
//! node is drawn (CSS pixels, relative to the parent's element). Most nodes
//! are a `<div>`; a slider with a known range is an `<input type=range>`
//! (screen readers on phones change it with their own gestures), a text
//! field is an `<input>` or `<textarea>` (so typing and the IME work in it
//! and the screen reader reads its text and caret). Such an element has no
//! child elements: the children of its node are left out.
//!
//! # The edits
//!
//! [`Mirror`] remembers which nodes have an element. [`Mirror::build`]
//! makes the whole copy from a snapshot; [`Mirror::update`] turns the
//! [`Change`]s between two snapshots into the few edits they need;
//! [`Page`] does it for each [`Update`] of the bridge. The
//! edits ([`Op`]) go to the page as one JSON array ([`encode`]), applied
//! in one call:
//!
//! ```text
//! ["n", id, parent|null, index, tag, {attrs}, [x, y, w, h], text|null]  make an element
//! ["a", id, {name: value|null}]   set (null: remove) attributes
//! ["t", id, text]                 set the element's own text
//! ["b", id, [x, y, w, h]]         place it
//! ["m", id, parent|null, index]   move it (with its children)
//! ["d", id]                       take it out of its parent; it comes back with "m"
//! ["r", id]                       remove it and forget it
//! ["c", id, start, end]           select characters start..end of a text field
//! ["f", id|null]                  give it the focus (null: no node has it)
//! ["s", "polite"|"assertive", text]  announce
//! ["z"]                           remove all
//! ```
//!
//! `index` is the place among the parent's child elements. The page's
//! events come back as one line each and [`request`] turns them into
//! [`Request`]s.

use super::local::{Applied, Local};
use crate::{AccessId, Change, Item, Live, Native, Request, Snapshot, Update, WindowKey};
use renderfi::{NodeId, Rect, Relation};
use rf_util::{FastMap, FastSet};
use std::fmt::Write;

/// The kind of element of a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tag {
    Div,
    /// `<input type=range>`: a slider with a known range.
    Range,
    /// `<input>`: a text field of one line.
    Input,
    /// `<textarea>`: a text field of more lines.
    TextArea,
}

impl Tag {
    pub fn of(item: &Item) -> Tag {
        match item.role.as_str() {
            "slider" if item.range.is_some_and(|r| known(r.min) && known(r.max) && r.min < r.max) => Tag::Range,
            "textbox" | "searchbox" if item.multiline => Tag::TextArea,
            "textbox" | "searchbox" => Tag::Input,
            _ => Tag::Div,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Tag::Div => "div",
            Tag::Range => "range",
            Tag::Input => "input",
            Tag::TextArea => "textarea",
        }
    }

    /// Text fields: the element shows the node's text and caret.
    fn is_field(self) -> bool {
        matches!(self, Tag::Input | Tag::TextArea)
    }
}

/// A range end the UI gave (`range_of` uses the f64 limits for "not set").
fn known(v: f64) -> bool {
    v.is_finite() && v != f64::MIN && v != f64::MAX
}

/// The DOM id of a node's element: `rf<node>`, or `rf<node>p<part>` for a
/// part of a native widget (hex).
pub(crate) fn dom_id(id: AccessId) -> String {
    match id.part {
        0 => format!("rf{:x}", id.node.0),
        p => format!("rf{:x}p{p:x}", id.node.0),
    }
}

/// The node of a DOM id from [`dom_id`].
pub(crate) fn parse_id(s: &str) -> Option<AccessId> {
    let rest = s.strip_prefix("rf")?;
    let (node, part) = rest.split_once('p').unwrap_or((rest, "0"));
    let hex = |s: &str| u64::from_str_radix(s, 16).ok();
    Some(AccessId { node: NodeId(hex(node)?), part: hex(part)? })
}

/// The ARIA role of a node (None: a plain element, as for text).
pub(crate) fn aria_role(item: &Item) -> Option<&str> {
    Some(match item.role.as_str() {
        "text" | "" | "none" | "generic" => return None,
        "image" => "img",
        "splitter" => "separator",
        "statusbar" => "status",
        // ARIA has no terminal: a text box that cannot be edited (see `attrs`)
        "terminal" => "textbox",
        "tree" if item.is_table() => "treegrid",
        "menuitem" if item.checked.is_some() => "menuitemcheckbox",
        r => r,
    })
}

/// Roles that take their name from their text (ARIA "name from content").
fn named_by_content(role: &str) -> bool {
    matches!(role, "button" | "menuitem" | "tab" | "option" | "checkbox" | "switch" | "radio" | "listitem" | "treeitem" | "heading" | "text" | "tooltip" | "link" | "cell" | "gridcell" | "columnheader" | "rowheader")
}

/// The element's own text: the name of text and of leaves named by their
/// text, a cell's value, a terminal's screen. Browse mode and braille read
/// it as page text. None: the name is `aria-label`.
pub(crate) fn content(item: &Item) -> Option<&str> {
    if item.role == "terminal" {
        return item.value.as_deref();
    }
    if !item.children.is_empty() || Tag::of(item) != Tag::Div {
        return None;
    }
    let text = match item.role.as_str() {
        "cell" | "gridcell" => item.text()?,
        r if named_by_content(r) => &item.name,
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// Roles that say whether they are selected (`aria-selected`).
fn selectable(role: &str) -> bool {
    matches!(role, "option" | "tab" | "row" | "gridcell" | "treeitem" | "cell" | "columnheader" | "rowheader")
}

fn word(b: bool) -> String {
    if b { "true" } else { "false" }.to_string()
}

/// The attributes of a node's element, in a fixed order. The same node in
/// the same snapshot always gives the same list, so two lists compare.
pub(crate) fn attrs(snap: &Snapshot, item: &Item) -> Vec<(&'static str, String)> {
    let mut a: Vec<(&'static str, String)> = Vec::new();
    let tag = Tag::of(item);
    if let Some(r) = aria_role(item) {
        a.push(("role", r.to_string()));
    }
    if !item.name.is_empty() && (content(item).is_none() || item.role == "terminal") {
        a.push(("aria-label", item.name.clone()));
    }
    let related = |kind: Relation| -> Vec<String> { item.relations.iter().filter(|(r, t)| *r == kind && snap.get(*t).is_some()).map(|(_, t)| dom_id(*t)).collect() };
    let described = related(Relation::DescribedBy);
    if !described.is_empty() {
        a.push(("aria-describedby", described.join(" ")));
    } else if !item.description.is_empty() {
        a.push(("aria-description", item.description.clone()));
    }
    let controls = related(Relation::Controls);
    if !controls.is_empty() {
        a.push(("aria-controls", controls.join(" ")));
    }
    match item.checked {
        Some(c) if item.role == "button" => a.push(("aria-pressed", word(c))),
        Some(c) => a.push(("aria-checked", word(c))),
        None => {}
    }
    if let Some(e) = item.expanded {
        a.push(("aria-expanded", word(e)));
    }
    if selectable(&item.role) {
        a.push(("aria-selected", word(item.selected)));
    }
    if item.disabled {
        a.push(("aria-disabled", word(true)));
    }
    if item.level > 0 {
        a.push(("aria-level", item.level.to_string()));
    }
    if item.set_size > 0 && item.pos_in_set > 0 {
        a.push(("aria-setsize", item.set_size.to_string()));
        a.push(("aria-posinset", item.pos_in_set.to_string()));
    }
    if let Some(r) = item.range {
        if tag == Tag::Range {
            // the input's own value: screen readers read and change it
            a.push(("min", r.min.to_string()));
            a.push(("max", r.max.to_string()));
            a.push(("step", if r.step > 0.0 { r.step.to_string() } else { "any".into() }));
            a.push(("value", r.value.to_string()));
        } else {
            a.push(("aria-valuenow", r.value.to_string()));
            if known(r.min) {
                a.push(("aria-valuemin", r.min.to_string()));
            }
            if known(r.max) {
                a.push(("aria-valuemax", r.max.to_string()));
            }
        }
        if let Some(v) = item.value.as_deref().filter(|v| !v.is_empty()) {
            a.push(("aria-valuetext", v.to_string()));
        }
    }
    if item.vertical && matches!(item.role.as_str(), "slider" | "scrollbar" | "separator" | "splitter") {
        a.push(("aria-orientation", "vertical".into()));
    }
    if tag.is_field() {
        a.push(("value", item.value.clone().unwrap_or_default()));
    }
    // a password field is a password input in the copy too, so the
    // browser and its password manager treat it as one (its value is the
    // mask dots; a fill comes back as `text`, a SetText)
    if tag == Tag::Input && item.protected {
        a.push(("type", "password".into()));
    }
    if item.role == "terminal" {
        a.push(("aria-roledescription", "terminal".into()));
        a.push(("aria-multiline", word(true)));
    }
    // a field that takes no typing (a terminal reads only)
    if (tag.is_field() || item.role == "terminal") && !item.disabled && (item.readonly || !item.actions.contains(&"edit")) {
        a.push(("aria-readonly", word(true)));
    }
    if item.is_table() {
        if let Some(n) = item.table.rows {
            a.push(("aria-rowcount", n.to_string()));
        }
        if let Some(n) = item.table.cols {
            a.push(("aria-colcount", n.to_string()));
        }
    }
    if item.is_row() || item.is_cell() {
        if let Some(r) = item.table.row {
            a.push(("aria-rowindex", (r + 1).to_string()));
        }
        if let Some(c) = item.table.col.filter(|_| item.is_cell()) {
            a.push(("aria-colindex", (c + 1).to_string()));
        }
    }
    // A live region speaks through the page's two live regions (`Op::Say`),
    // which also speak a region that just appeared (browsers often miss
    // those). Its own element stays quiet, so nothing is said twice.
    if item.live().is_some() {
        a.push(("aria-live", "off".into()));
    }
    if item.focusable() {
        // the focused node is the one Tab finds when it comes into the page
        a.push(("tabindex", if snap.focus == Some(item.id) { "0" } else { "-1" }.into()));
    }
    a
}

/// Where the element goes, relative to its parent's element: x, y, width,
/// height in CSS pixels (the logical pixels of the window).
pub(crate) fn rect(snap: &Snapshot, item: &Item) -> [f32; 4] {
    let b = item.bounds;
    let p = item.parent.and_then(|p| snap.get(p)).map_or(Rect::default(), |p| p.bounds);
    [b.x - p.x, b.y - p.y, b.width.max(0.0), b.height.max(0.0)]
}

/// One edit of the page's copy (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Op {
    New { id: AccessId, parent: Option<AccessId>, index: usize, tag: Tag, attrs: Vec<(&'static str, String)>, rect: [f32; 4], text: Option<String> },
    Attrs(AccessId, Vec<(&'static str, Option<String>)>),
    Text(AccessId, String),
    Bounds(AccessId, [f32; 4]),
    Move { id: AccessId, parent: Option<AccessId>, index: usize },
    Detach(AccessId),
    Remove(AccessId),
    Caret(AccessId, usize, usize),
    Focus(Option<AccessId>),
    Say(Live, String),
    Clear,
}

/// Which nodes have an element in the page (see the module docs).
#[derive(Debug, Default)]
pub(crate) struct Mirror {
    present: FastMap<AccessId, Tag>,
    /// The elements made by the edits being built.
    made: FastSet<AccessId>,
}

impl Mirror {
    /// The edits that make the whole copy of `snap` (the copy before, if
    /// any, goes away).
    pub fn build(&mut self, snap: &Snapshot) -> Vec<Op> {
        let mut o = Vec::new();
        if !self.present.is_empty() {
            o.push(Op::Clear);
            self.present.clear();
        }
        self.made.clear();
        if let Some(root) = snap.root() {
            self.place(&mut o, snap, root.id, None, 0);
        }
        o.push(Op::Focus(self.shown(snap, snap.focus)));
        if let Some(c) = snap.caret.filter(|c| self.is_field(c.node)) {
            o.push(Op::Caret(c.node, c.selection.0, c.selection.1));
        }
        o
    }

    /// The edits that turn the copy of `old` into the copy of `new`.
    pub fn update(&mut self, old: &Snapshot, new: &Snapshot, changes: &[Change]) -> Vec<Op> {
        let mut o = Vec::new();
        self.made.clear();
        // 1. elements of nodes that are gone
        for item in &old.items {
            if new.get(item.id).is_none() && self.present.remove(&item.id).is_some() {
                o.push(Op::Remove(item.id));
            }
        }
        // a node that needs another kind of element is made again
        let mut remade: Vec<AccessId> = Vec::new();
        for c in changes {
            if let Change::Role(id) | Change::States(id) = c
                && let (Some(&tag), Some(item)) = (self.present.get(id), new.get(*id))
                && Tag::of(item) != tag
            {
                self.present.remove(id);
                o.push(Op::Remove(*id));
                remade.push(*id);
            }
        }
        // 2. children that stay but leave their place
        for c in changes {
            if let Change::Children { removed, .. } = c {
                for (_, id) in removed {
                    if new.get(*id).is_some() && self.present.contains_key(id) {
                        o.push(Op::Detach(*id));
                    }
                }
            }
        }
        // 3. children that come (removals first, so the places are right)
        for c in changes {
            if let Change::Children { parent, added, .. } = c
                && parent.is_none_or(|p| self.present.get(&p) == Some(&Tag::Div))
            {
                for &(i, id) in added {
                    self.place(&mut o, new, id, *parent, i);
                }
            }
        }
        for &id in &remade {
            if let (Some(item), Some(i)) = (new.get(id), new.index_in_parent(id))
                && item.parent.is_none_or(|p| self.present.get(&p) == Some(&Tag::Div))
            {
                self.place(&mut o, new, id, item.parent, i);
            }
        }
        // 4. attributes, text, places, caret, focus, announcements
        let mut props: Vec<AccessId> = Vec::new();
        let mut bounds: Vec<AccessId> = Vec::new();
        let mut caret = false;
        let mut focus = false;
        for c in changes {
            match c {
                Change::Name(id) | Change::Description(id) | Change::Role(id) | Change::States(id) => props.push(*id),
                Change::Value(id) => {
                    props.push(*id);
                    caret |= new.caret.is_some_and(|c| c.node == *id);
                }
                // an element shows its text only while it has no children
                Change::Children { parent: Some(p), .. } => props.push(*p),
                Change::Focus { old: a, new: b } => {
                    props.extend(a.iter().chain(b.iter()));
                    focus = true;
                }
                Change::Bounds(id) => {
                    bounds.push(*id);
                    bounds.extend(new.get(*id).map(|i| i.children.iter()).into_iter().flatten());
                }
                Change::Caret(_) | Change::TextSelection(_) => caret = true,
                Change::Children { parent: None, .. } | Change::Selection(_) | Change::Announce { .. } => {}
            }
        }
        let mut done: FastSet<AccessId> = FastSet::default();
        for id in props {
            if done.insert(id) {
                self.props(&mut o, old, new, id);
            }
        }
        done.clear();
        for id in bounds {
            if done.insert(id)
                && self.kept(id)
                && let (Some(a), Some(b)) = (old.get(id), new.get(id))
            {
                let r = rect(new, b);
                if rect(old, a) != r {
                    o.push(Op::Bounds(id, r));
                }
            }
        }
        // a remade element lost the DOM focus
        focus |= new.focus.is_some_and(|f| self.made.contains(&f));
        if focus {
            o.push(Op::Focus(self.shown(new, new.focus)));
        }
        if let Some(c) = new.caret.filter(|c| (caret || self.made.contains(&c.node)) && self.is_field(c.node)) {
            o.push(Op::Caret(c.node, c.selection.0, c.selection.1));
        }
        for c in changes {
            if let Change::Announce { id, text, live } = c {
                // a new alert: the browser says it itself
                let alert = self.made.contains(id) && new.get(*id).is_some_and(|i| i.role == "alert");
                if !alert {
                    o.push(Op::Say(*live, text.clone()));
                }
            }
        }
        o
    }

    /// The edits that remove the whole copy.
    pub fn clear(&mut self) -> Vec<Op> {
        self.present.clear();
        vec![Op::Clear]
    }

    /// The element of `id` existed before these edits.
    fn kept(&self, id: AccessId) -> bool {
        self.present.contains_key(&id) && !self.made.contains(&id)
    }

    fn is_field(&self, id: AccessId) -> bool {
        self.present.get(&id).is_some_and(|t| t.is_field())
    }

    /// The node itself, or the nearest one above it with an element (a
    /// node inside a text field has none).
    fn shown(&self, snap: &Snapshot, id: Option<AccessId>) -> Option<AccessId> {
        let mut cur = id;
        while let Some(c) = cur {
            if self.present.contains_key(&c) {
                return Some(c);
            }
            cur = snap.get(c).and_then(|i| i.parent);
        }
        None
    }

    /// Puts the element of `id` at `index` in `parent`: moves it when it
    /// exists, else makes it and its children.
    fn place(&mut self, o: &mut Vec<Op>, snap: &Snapshot, id: AccessId, parent: Option<AccessId>, index: usize) {
        if self.present.contains_key(&id) {
            o.push(Op::Move { id, parent, index });
            return;
        }
        let Some(item) = snap.get(id) else { return };
        let tag = Tag::of(item);
        self.present.insert(id, tag);
        self.made.insert(id);
        o.push(Op::New { id, parent, index, tag, attrs: attrs(snap, item), rect: rect(snap, item), text: content(item).map(str::to_string) });
        for (k, &c) in item.children.iter().enumerate() {
            if tag == Tag::Div {
                self.place(o, snap, c, Some(id), k);
            } else {
                self.forget(o, snap, c);
            }
        }
    }

    /// Removes the elements of `id` and the nodes under it (children of a
    /// node whose element has none).
    fn forget(&mut self, o: &mut Vec<Op>, snap: &Snapshot, id: AccessId) {
        if self.present.remove(&id).is_some() {
            o.push(Op::Remove(id));
        }
        for &c in snap.get(id).map(|i| i.children.as_slice()).unwrap_or_default() {
            self.forget(o, snap, c);
        }
    }

    /// The attribute and text edits of a node that has an element.
    fn props(&self, o: &mut Vec<Op>, old: &Snapshot, new: &Snapshot, id: AccessId) {
        let (Some(a), Some(b)) = (old.get(id), new.get(id)) else { return };
        if !self.kept(id) {
            return;
        }
        let (was, now) = (attrs(old, a), attrs(new, b));
        let mut set: Vec<(&'static str, Option<String>)> = Vec::new();
        for (k, v) in &now {
            if !was.iter().any(|(k2, v2)| k2 == k && v2 == v) {
                set.push((k, Some(v.clone())));
            }
        }
        for (k, _) in &was {
            if !now.iter().any(|(k2, _)| k2 == k) {
                set.push((k, None));
            }
        }
        if !set.is_empty() {
            o.push(Op::Attrs(id, set));
        }
        if content(a) != content(b) {
            o.push(Op::Text(id, content(b).unwrap_or("").to_string()));
        }
    }
}

/// What the page keeps of the bridge: the windows, the copy, and the
/// window the copy shows (the page has one: the window of the canvas,
/// [`Native::Web`], else the first one with a snapshot).
#[derive(Debug, Default)]
pub(crate) struct Page {
    pub local: Local,
    pub mirror: Mirror,
    pub key: Option<WindowKey>,
}

impl Page {
    pub fn new(app_name: &str) -> Page {
        Page { local: Local::new(app_name), ..Page::default() }
    }

    /// Keeps `u` and returns the edits of the copy it makes.
    pub fn update(&mut self, u: Update) -> Vec<Op> {
        match self.local.update(u) {
            Applied::First(key) => {
                let canvas = self.local.by_native(Native::Web).map(|w| w.key);
                if self.key.is_some_and(|k| k != key) || canvas.is_some_and(|k| k != key) {
                    return Vec::new();
                }
                self.key = Some(key);
                self.local.get(key).and_then(|w| w.snap.as_ref()).map(|s| self.mirror.build(s)).unwrap_or_default()
            }
            Applied::Changes { key, old, changes } if self.key == Some(key) => match self.local.get(key).and_then(|w| w.snap.as_ref()) {
                Some(new) => self.mirror.update(&old, new, &changes),
                None => Vec::new(),
            },
            Applied::Closed(w) if self.key == Some(w.key) => {
                self.key = None;
                self.mirror.clear()
            }
            Applied::Quit => self.mirror.clear(),
            _ => Vec::new(),
        }
    }

    /// The request of an event line of the page (see [`request`]), with
    /// the window it is for.
    pub fn request(&self, line: &str) -> Option<(WindowKey, Request)> {
        let key = self.key?;
        Some((key, request(self.local.get(key)?.snap.as_ref()?, line)?))
    }
}

/// The edits as the page reads them: one JSON array, one edit a line.
/// Empty when there are none.
pub(crate) fn encode(ops: &[Op]) -> String {
    let mut s = String::new();
    for op in ops {
        s.push_str(if s.is_empty() { "[" } else { ",\n" });
        match op {
            Op::New { id, parent, index, tag, attrs, rect, text } => {
                s.push_str("[\"n\",");
                put_id(&mut s, Some(*id));
                s.push(',');
                put_id(&mut s, *parent);
                let _ = write!(s, ",{index},\"{}\",{{", tag.name());
                for (i, (k, v)) in attrs.iter().enumerate() {
                    if i > 0 {
                        s.push(',');
                    }
                    put_str(&mut s, k);
                    s.push(':');
                    put_str(&mut s, v);
                }
                s.push_str("},");
                put_rect(&mut s, rect);
                s.push(',');
                match text {
                    Some(t) => put_str(&mut s, t),
                    None => s.push_str("null"),
                }
            }
            Op::Attrs(id, set) => {
                s.push_str("[\"a\",");
                put_id(&mut s, Some(*id));
                s.push_str(",{");
                for (i, (k, v)) in set.iter().enumerate() {
                    if i > 0 {
                        s.push(',');
                    }
                    put_str(&mut s, k);
                    s.push(':');
                    match v {
                        Some(v) => put_str(&mut s, v),
                        None => s.push_str("null"),
                    }
                }
                s.push('}');
            }
            Op::Text(id, text) => {
                s.push_str("[\"t\",");
                put_id(&mut s, Some(*id));
                s.push(',');
                put_str(&mut s, text);
            }
            Op::Bounds(id, rect) => {
                s.push_str("[\"b\",");
                put_id(&mut s, Some(*id));
                s.push(',');
                put_rect(&mut s, rect);
            }
            Op::Move { id, parent, index } => {
                s.push_str("[\"m\",");
                put_id(&mut s, Some(*id));
                s.push(',');
                put_id(&mut s, *parent);
                let _ = write!(s, ",{index}");
            }
            Op::Detach(id) => {
                s.push_str("[\"d\",");
                put_id(&mut s, Some(*id));
            }
            Op::Remove(id) => {
                s.push_str("[\"r\",");
                put_id(&mut s, Some(*id));
            }
            Op::Caret(id, a, b) => {
                s.push_str("[\"c\",");
                put_id(&mut s, Some(*id));
                let _ = write!(s, ",{a},{b}");
            }
            Op::Focus(id) => {
                s.push_str("[\"f\",");
                put_id(&mut s, *id);
            }
            Op::Say(live, text) => {
                s.push_str(if *live == Live::Assertive { "[\"s\",\"assertive\"," } else { "[\"s\",\"polite\"," });
                put_str(&mut s, text);
            }
            Op::Clear => s.push_str("[\"z\""),
        }
        s.push(']');
    }
    if !s.is_empty() {
        s.push(']');
    }
    s
}

fn put_id(s: &mut String, id: Option<AccessId>) {
    match id {
        Some(id) => {
            s.push('"');
            s.push_str(&dom_id(id));
            s.push('"');
        }
        None => s.push_str("null"),
    }
}

fn put_str(s: &mut String, t: &str) {
    s.push('"');
    for c in t.chars() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\t' => s.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(s, "\\u{:04x}", c as u32);
            }
            c => s.push(c),
        }
    }
    s.push('"');
}

/// Pixels to 1/100, which is plenty for a screen reader's focus box.
fn put_rect(s: &mut String, r: &[f32; 4]) {
    s.push('[');
    for (i, v) in r.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        let v = if v.is_finite() { (v * 100.0).round() / 100.0 } else { 0.0 };
        let _ = write!(s, "{v}");
    }
    s.push(']');
}

/// What the page asks, from one event line of `web/renderfi.js`:
///
/// ```text
/// click <id>          a click on the element (a screen reader's "activate")
/// focus <id>          the screen reader moved the DOM focus there
/// value <id> <n>      a new value of a range input
/// step <id> up|down   one step of a slider (a range input without a step)
/// expand <id> 1|0     open or close
/// text <id> <text>    a new text of a field that was not typed key by key
/// select <id> <a> <b> characters a..b of a field were selected
/// scroll <id>         show the node
/// ```
///
/// None when the line is not understood or the node is not in `snap`.
pub(crate) fn request(snap: &Snapshot, line: &str) -> Option<Request> {
    let mut it = line.splitn(3, ' ');
    let (kind, id, rest) = (it.next()?, parse_id(it.next()?)?, it.next().unwrap_or(""));
    let item = snap.get(id)?;
    Some(match kind {
        "click" => click(item),
        "focus" => Request::Focus(id),
        "value" => {
            let v = rest.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
            let v = match item.range {
                Some(r) if r.min <= r.max => v.clamp(r.min, r.max),
                _ => v,
            };
            Request::SetValue(id, v)
        }
        "step" => Request::Step(id, rest == "up"),
        "expand" => Request::Expand(id, rest == "1"),
        "text" => Request::SetText(id, rest.to_string()),
        "select" => {
            let (a, b) = rest.split_once(' ')?;
            Request::Select(id, a.parse().ok()?, b.parse().ok()?)
        }
        "scroll" => Request::ScrollIntoView(id),
        _ => return None,
    })
}

/// What a click of a screen reader does, as the Linux bridge's first
/// action: press, toggle, start editing, or open and close.
fn click(item: &Item) -> Request {
    let id = item.id;
    if id.part != 0 {
        return match item.actions.first() {
            Some(&a) => Request::Part(id, a),
            None => Request::Click(id),
        };
    }
    if item.actions.contains(&"click") {
        return Request::Click(id);
    }
    if item.actions.contains(&"edit") {
        return Request::Focus(id);
    }
    match item.expanded {
        Some(open) => Request::Expand(id, !open),
        None => Request::Click(id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Caret, Range, diff};
    use renderfi::TableInfo;

    fn id(n: u64) -> AccessId {
        AccessId::node(NodeId(n))
    }

    fn item(n: u64, parent: Option<u64>, role: &str, children: &[u64]) -> Item {
        Item {
            id: id(n),
            parent: parent.map(id),
            children: children.iter().map(|&c| id(c)).collect(),
            role: role.into(),
            name: String::new(),
            description: String::new(),
            value: None,
            range: None,
            vertical: false,
            bounds: Rect { x: n as f32 * 10.0, y: 5.0, width: 100.0, height: 20.0 },
            focused: false,
            disabled: false,
            checked: None,
            expanded: None,
            selected: false,
            multiline: false,
            protected: false,
            readonly: false,
            level: 0,
            set_size: 0,
            pos_in_set: 0,
            actions: Vec::new(),
            relations: Vec::new(),
            caret: None,
            table: TableInfo::default(),
            geometry: None,
        }
    }

    fn named(mut i: Item, name: &str) -> Item {
        i.name = name.into();
        i
    }

    fn snap(items: Vec<Item>, focus: Option<u64>) -> Snapshot {
        Snapshot::from_items(items, focus.map(id), None)
    }

    fn get<'a>(a: &'a [(&'static str, String)], k: &str) -> Option<&'a str> {
        a.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str())
    }

    /// One element of [`Dom`]: its parent (None: taken out; Some(None):
    /// the layer), child elements, tag, attributes and text.
    struct El {
        parent: Option<Option<AccessId>>,
        kids: Vec<AccessId>,
        tag: Tag,
        attrs: FastMap<&'static str, String>,
        text: String,
    }

    /// The page's copy, as `web/renderfi.js` keeps it: each element's
    /// parent (None: the layer) and child elements, its tag, attributes and
    /// text; the focus; what was said.
    #[derive(Default)]
    struct Dom {
        el: FastMap<AccessId, El>,
        top: Vec<AccessId>,
        focus: Option<AccessId>,
        said: Vec<String>,
    }

    impl Dom {
        fn kids(&mut self, p: Option<AccessId>) -> &mut Vec<AccessId> {
            match p {
                Some(p) => &mut self.el.get_mut(&p).unwrap().kids,
                None => &mut self.top,
            }
        }

        fn detach(&mut self, id: AccessId) {
            // (a parent removed before keeps its children, as in the DOM)
            match self.el[&id].parent {
                Some(Some(p)) if self.el.contains_key(&p) => self.kids(Some(p)).retain(|&c| c != id),
                Some(None) => self.top.retain(|&c| c != id),
                _ => {}
            }
            self.el.get_mut(&id).unwrap().parent = None;
        }

        fn insert(&mut self, id: AccessId, p: Option<AccessId>, i: usize) {
            let kids = self.kids(p);
            assert!(i <= kids.len(), "index {i} is past the end");
            kids.insert(i, id);
            self.el.get_mut(&id).unwrap().parent = Some(p);
        }

        fn apply(&mut self, ops: &[Op]) {
            for op in ops {
                match op {
                    Op::New { id, parent, index, tag, attrs, text, .. } => {
                        assert!(!self.el.contains_key(id), "{id:?} made twice");
                        self.el.insert(*id, El { parent: None, kids: Vec::new(), tag: *tag, attrs: attrs.iter().map(|(k, v)| (*k, v.clone())).collect(), text: text.clone().unwrap_or_default() });
                        self.insert(*id, *parent, *index);
                    }
                    Op::Attrs(id, set) => {
                        let a = &mut self.el.get_mut(id).unwrap().attrs;
                        for (k, v) in set {
                            match v {
                                Some(v) => a.insert(k, v.clone()),
                                None => a.remove(k),
                            };
                        }
                    }
                    Op::Text(id, t) => self.el.get_mut(id).unwrap().text = t.clone(),
                    Op::Bounds(id, _) => assert!(self.el.contains_key(id)),
                    Op::Move { id, parent, index } => {
                        self.detach(*id);
                        self.insert(*id, *parent, *index);
                    }
                    Op::Detach(id) => self.detach(*id),
                    Op::Remove(id) => {
                        self.detach(*id);
                        self.el.remove(id);
                    }
                    Op::Caret(id, ..) => assert!(self.el.contains_key(id)),
                    Op::Focus(f) => self.focus = *f,
                    Op::Say(_, t) => self.said.push(t.clone()),
                    Op::Clear => *self = Dom::default(),
                }
            }
        }

        /// Every element in the page under the layer, depth first.
        fn shown(&self) -> Vec<AccessId> {
            let mut out = Vec::new();
            let mut stack: Vec<AccessId> = self.top.iter().rev().copied().collect();
            while let Some(c) = stack.pop() {
                out.push(c);
                stack.extend(self.el[&c].kids.iter().rev());
            }
            out
        }

        /// The page is the copy of `s`: the same nodes in the same order
        /// with the same parents, attributes and text; nothing else is kept.
        fn check(&self, s: &Snapshot) {
            // tree order, not looking inside elements that have no children
            let mut want = Vec::new();
            let mut stack: Vec<AccessId> = s.root().map(|r| r.id).into_iter().collect();
            while let Some(c) = stack.pop() {
                want.push(c);
                let item = s.get(c).unwrap();
                if Tag::of(item) == Tag::Div {
                    stack.extend(item.children.iter().rev());
                }
            }
            let got = self.shown();
            assert_eq!(got, want);
            assert_eq!(self.el.len(), got.len(), "elements that are not in the page are kept");
            for i in got {
                let item = s.get(i).unwrap();
                let El { parent, tag, attrs: a, text, .. } = &self.el[&i];
                assert_eq!(*parent, Some(item.parent));
                assert_eq!(*tag, Tag::of(item));
                let mut want: Vec<(&str, String)> = attrs(s, item);
                want.sort();
                let mut got: Vec<(&str, String)> = a.iter().map(|(k, v)| (*k, v.clone())).collect();
                got.sort();
                assert_eq!(got, want, "attributes of {i:?}");
                assert_eq!(text, content(item).unwrap_or(""));
            }
        }
    }

    /// Builds `steps[0]`, then updates to each next one; after each the
    /// page must be the copy of the snapshot. Returns the page and the
    /// edits of the last step.
    fn play(steps: &[Snapshot]) -> (Dom, Vec<Op>) {
        let mut m = Mirror::default();
        let mut page = Dom::default();
        let mut last = m.build(&steps[0]);
        page.apply(&last);
        page.check(&steps[0]);
        for w in steps.windows(2) {
            last = m.update(&w[0], &w[1], &diff(&w[0], &w[1]));
            page.apply(&last);
            page.check(&w[1]);
            assert_eq!(page.focus, m.shown(&w[1], w[1].focus));
        }
        (page, last)
    }

    #[test]
    fn roles_and_attributes() {
        let mut b = named(item(2, Some(1), "button", &[]), "OK");
        b.actions = vec!["click"];
        let mut c = named(item(3, Some(1), "checkbox", &[]), "Wifi");
        (c.checked, c.disabled) = (Some(true), true);
        let mut h = named(item(4, Some(1), "heading", &[]), "Title");
        h.level = 2;
        let mut t = named(item(5, Some(1), "treeitem", &[]), "src");
        (t.expanded, t.selected, t.level) = (Some(false), true, 3);
        let mut img = named(item(6, Some(1), "image", &[]), "Logo");
        img.relations = vec![(Relation::DescribedBy, id(4)), (Relation::Controls, id(3))];
        let s = snap(vec![item(1, None, "group", &[2, 3, 4, 5, 6]), b, c, h, t, img], Some(2));
        let a = |n| attrs(&s, s.get(id(n)).unwrap());
        // a button is named by its text, and has the focus
        assert_eq!(a(2), vec![("role", "button".into()), ("tabindex", "0".into())]);
        assert_eq!(content(s.get(id(2)).unwrap()), Some("OK"));
        assert_eq!(get(&a(3), "aria-checked"), Some("true"));
        assert_eq!(get(&a(3), "aria-disabled"), Some("true"));
        assert_eq!(get(&a(3), "tabindex"), Some("-1"));
        assert_eq!(get(&a(4), "aria-level"), Some("2"));
        assert_eq!(get(&a(5), "aria-expanded"), Some("false"));
        assert_eq!(get(&a(5), "aria-selected"), Some("true"));
        let i = a(6);
        assert_eq!(get(&i, "role"), Some("img"));
        assert_eq!(get(&i, "aria-label"), Some("Logo"));
        assert_eq!(get(&i, "aria-describedby"), Some("rf4"));
        assert_eq!(get(&i, "aria-controls"), Some("rf3"));
        assert_eq!(get(&i, "tabindex"), None);
        // the group has no name and no text
        assert_eq!(a(1), vec![("role", "group".into())]);
        assert_eq!(content(s.get(id(1)).unwrap()), None);
    }

    #[test]
    fn values_fields_tables_and_live_regions() {
        let mut slider = named(item(2, Some(1), "slider", &[]), "Volume");
        (slider.range, slider.value) = (Some(Range { value: 0.5, min: 0.0, max: 1.0, step: 0.1 }), Some("50 %".into()));
        let mut spin = named(item(3, Some(1), "spinbutton", &[]), "Count");
        spin.range = Some(Range { value: 4.0, min: f64::MIN, max: f64::MAX, step: 0.0 });
        let mut field = named(item(4, Some(1), "textbox", &[]), "Name");
        (field.value, field.actions) = (Some("Ann".into()), vec!["edit"]);
        let mut area = item(5, Some(1), "textbox", &[]);
        (area.multiline, area.value) = (true, Some("a\nb".into()));
        let mut grid = item(6, Some(1), "grid", &[7]);
        grid.table = TableInfo { rows: Some(100), cols: Some(3), row: None, col: None };
        let mut cell = named(item(7, Some(6), "gridcell", &[]), "x");
        (cell.value, cell.table) = (Some("42".into()), TableInfo { rows: None, cols: None, row: Some(9), col: Some(1) });
        let toast = named(item(8, Some(1), "status", &[]), "Saved");
        let mut term = named(item(9, Some(1), "terminal", &[]), "Shell");
        term.value = Some("$ ls".into());
        let s = snap(vec![item(1, None, "group", &[2, 3, 4, 5, 6, 8, 9]), slider, spin, field, area, grid, cell, toast, term], None);
        let at = |n| s.get(id(n)).unwrap();
        let a = |n| attrs(&s, at(n));
        assert_eq!(Tag::of(at(2)), Tag::Range);
        assert_eq!(a(2).iter().filter(|(k, _)| matches!(*k, "min" | "max" | "step" | "value" | "aria-valuetext")).cloned().collect::<Vec<_>>(), vec![
            ("min", "0".into()),
            ("max", "1".into()),
            ("step", "0.1".into()),
            ("value", "0.5".into()),
            ("aria-valuetext", "50 %".into())
        ]);
        // no range: an ARIA spin button without limits
        assert_eq!(Tag::of(at(3)), Tag::Div);
        assert_eq!(get(&a(3), "aria-valuenow"), Some("4"));
        assert_eq!(get(&a(3), "aria-valuemin"), None);
        assert_eq!(Tag::of(at(4)), Tag::Input);
        assert_eq!(get(&a(4), "value"), Some("Ann"));
        assert_eq!(get(&a(4), "aria-label"), Some("Name"));
        assert_eq!(get(&a(4), "aria-readonly"), None);
        assert_eq!(Tag::of(at(5)), Tag::TextArea);
        assert_eq!(get(&a(5), "aria-readonly"), Some("true"));
        assert_eq!(get(&a(6), "aria-rowcount"), Some("100"));
        assert_eq!((get(&a(7), "aria-rowindex"), get(&a(7), "aria-colindex")), (Some("10"), Some("2")));
        assert_eq!(content(at(7)), Some("42"));
        assert_eq!(get(&a(8), "aria-live"), Some("off"));
        assert_eq!(get(&a(9), "role"), Some("textbox"));
        assert_eq!(get(&a(9), "aria-roledescription"), Some("terminal"));
        assert_eq!(content(at(9)), Some("$ ls"));
        assert_eq!(get(&a(9), "aria-label"), Some("Shell"));
    }

    #[test]
    fn the_first_build_in_json() {
        let mut b = named(item(2, Some(1), "button", &[]), "Say \"hi\"\n");
        b.actions = vec!["click"];
        let s = snap(vec![item(1, None, "group", &[2]), b], Some(2));
        let mut m = Mirror::default();
        let ops = m.build(&s);
        // a second build starts again from nothing, as does a window that closes
        assert_eq!(m.build(&s)[0], Op::Clear);
        assert_eq!(encode(&m.clear()), "[[\"z\"]]");
        assert!(m.build(&s)[0] != Op::Clear);
        assert_eq!(
            encode(&ops),
            "[[\"n\",\"rf1\",null,0,\"div\",{\"role\":\"group\"},[10,5,100,20],null],\n\
             [\"n\",\"rf2\",\"rf1\",0,\"div\",{\"role\":\"button\",\"tabindex\":\"0\"},[10,0,100,20],\"Say \\\"hi\\\"\\n\"],\n\
             [\"f\",\"rf2\"]]"
        );
        assert_eq!(encode(&[]), "");
        assert_eq!(dom_id(AccessId { node: NodeId(255), part: 3 }), "rfffp3");
        assert_eq!(parse_id("rfffp3"), Some(AccessId { node: NodeId(255), part: 3 }));
        assert_eq!(parse_id("x1"), None);
    }

    #[test]
    fn changes_make_few_edits() {
        let root = |kids: &[u64]| item(1, None, "list", kids);
        let li = |n: u64, name: &str| named(item(n, Some(1), "listitem", &[]), name);
        let a = snap(vec![root(&[2, 3, 4]), li(2, "a"), li(3, "b"), li(4, "c")], None);
        // a new name: one text edit
        let b = snap(vec![root(&[2, 3, 4]), li(2, "a"), li(3, "B"), li(4, "c")], None);
        let (_, ops) = play(&[a.clone(), b.clone()]);
        assert_eq!(ops, vec![Op::Text(id(3), "B".into())]);
        // one item goes, one comes
        let c = snap(vec![root(&[2, 4, 5]), li(2, "a"), li(4, "c"), li(5, "d")], None);
        let (_, ops) = play(&[b.clone(), c.clone()]);
        assert!(ops.contains(&Op::Remove(id(3))));
        assert!(matches!(ops.iter().find(|o| matches!(o, Op::New { .. })), Some(Op::New { id: i, index: 2, .. }) if *i == id(5)));
        assert_eq!(ops.len(), 2);
        // the order changes: the items move, none is made again
        let d = snap(vec![root(&[5, 4, 2]), li(2, "a"), li(4, "c"), li(5, "d")], None);
        let (_, ops) = play(&[c, d]);
        assert!(ops.iter().all(|o| matches!(o, Op::Detach(_) | Op::Move { .. })), "{ops:?}");
    }

    #[test]
    fn nodes_move_between_parents_and_change_kind() {
        let g = |n: u64, p: Option<u64>, kids: &[u64]| item(n, p, "group", kids);
        let mut s1 = vec![g(1, None, &[2, 3]), g(2, Some(1), &[4]), g(3, Some(1), &[]), g(4, Some(2), &[5]), named(item(5, Some(4), "text", &[]), "deep")];
        let a = snap(s1.clone(), None);
        // 4 (with 5) moves from 2 to 3, and 2 goes away
        s1 = vec![g(1, None, &[3]), g(3, Some(1), &[4]), g(4, Some(3), &[5]), named(item(5, Some(4), "text", &[]), "deep")];
        let b = snap(s1.clone(), None);
        // 3 goes, 4 comes under a new node 6
        let c = snap(vec![g(1, None, &[6]), g(6, Some(1), &[4]), g(4, Some(6), &[5]), named(item(5, Some(4), "text", &[]), "deep")], None);
        // 4 becomes a text field: its children have no element
        let mut f = item(4, Some(6), "textbox", &[5]);
        f.value = Some("deep".into());
        let d = snap(vec![g(1, None, &[6]), g(6, Some(1), &[4]), f.clone(), named(item(5, Some(4), "text", &[]), "deep")], Some(4));
        // and a group again
        let e = snap(vec![g(1, None, &[6]), g(6, Some(1), &[4]), g(4, Some(6), &[5]), named(item(5, Some(4), "text", &[]), "deep")], Some(5));
        // a new root
        let r = snap(vec![g(9, None, &[4]), g(4, Some(9), &[])], None);
        let (page, _) = play(&[a, b, c, d, e, r]);
        assert_eq!(page.top, vec![id(9)]);
    }

    #[test]
    fn focus_caret_bounds_and_announcements() {
        let mut f = named(item(2, Some(1), "textbox", &[]), "Name");
        (f.value, f.actions) = (Some("héllo".into()), vec!["edit"]);
        let mut b = named(item(3, Some(1), "button", &[]), "Go");
        b.actions = vec!["click"];
        let a = snap(vec![item(1, None, "group", &[2, 3]), f.clone(), b.clone()], Some(3));
        // the focus goes to the field, which has a caret
        let mut moved = f.clone();
        moved.bounds.y += 7.0;
        let b2 = Snapshot::from_items(vec![item(1, None, "group", &[2, 3]), moved, b.clone()], Some(id(2)), Some(Caret { node: id(2), offset: 3, selection: (1, 3) }));
        let (_, ops) = play(&[a.clone(), b2.clone()]);
        assert!(ops.contains(&Op::Attrs(id(3), vec![("tabindex", Some("-1".into()))])));
        assert!(ops.contains(&Op::Attrs(id(2), vec![("tabindex", Some("0".into()))])));
        assert!(ops.contains(&Op::Focus(Some(id(2)))));
        assert!(ops.contains(&Op::Caret(id(2), 1, 3)));
        assert!(ops.contains(&Op::Bounds(id(2), [10.0, 7.0, 100.0, 20.0])));
        // a status appears: said politely; an alert appears: the browser says it
        let toast = named(item(4, Some(1), "status", &[]), "Saved");
        let alert = named(item(5, Some(1), "alert", &[]), "Failed");
        let c = Snapshot::from_items(vec![item(1, None, "group", &[2, 3, 4, 5]), f.clone(), b.clone(), toast, alert], Some(id(2)), None);
        let (page, ops) = play(&[b2.clone(), c.clone()]);
        assert_eq!(page.said, vec!["Saved".to_string()]);
        assert!(!ops.iter().any(|o| matches!(o, Op::Say(Live::Assertive, _))));
        // the alert's text changes: said at once
        let alert2 = named(item(5, Some(1), "alert", &[]), "Failed again");
        let d = Snapshot::from_items(vec![item(1, None, "group", &[2, 3, 4, 5]), f, b, named(item(4, Some(1), "status", &[]), "Saved"), alert2], Some(id(2)), None);
        let (_, ops) = play(&[c, d]);
        assert!(ops.contains(&Op::Say(Live::Assertive, "Failed again".into())));
        assert!(encode(&ops).contains("[\"s\",\"assertive\",\"Failed again\"]"));
    }

    #[test]
    fn page_events_become_requests() {
        let mut b = item(2, Some(1), "button", &[]);
        b.actions = vec!["click"];
        let mut f = item(3, Some(1), "textbox", &[]);
        f.actions = vec!["edit"];
        let mut s = item(4, Some(1), "slider", &[]);
        s.range = Some(Range { value: 1.0, min: 0.0, max: 10.0, step: 1.0 });
        let mut t = item(5, Some(1), "treeitem", &[]);
        t.expanded = Some(false);
        let mut part = item(6, Some(1), "button", &[]);
        (part.id.part, part.actions) = (7, vec!["increment"]);
        let snap = snap(vec![item(1, None, "group", &[2, 3, 4, 5]), b, f, s, t, part], None);
        let p = AccessId { node: NodeId(6), part: 7 };
        assert_eq!(request(&snap, "click rf2"), Some(Request::Click(id(2))));
        assert_eq!(request(&snap, "click rf3"), Some(Request::Focus(id(3))));
        assert_eq!(request(&snap, "click rf5"), Some(Request::Expand(id(5), true)));
        assert_eq!(request(&snap, "click rf6p7"), Some(Request::Part(p, "increment")));
        assert_eq!(request(&snap, "focus rf3"), Some(Request::Focus(id(3))));
        assert_eq!(request(&snap, "value rf4 12.5"), Some(Request::SetValue(id(4), 10.0)));
        assert_eq!(request(&snap, "value rf4 nope"), None);
        assert_eq!(request(&snap, "step rf4 up"), Some(Request::Step(id(4), true)));
        assert_eq!(request(&snap, "step rf4 down"), Some(Request::Step(id(4), false)));
        assert_eq!(request(&snap, "expand rf5 0"), Some(Request::Expand(id(5), false)));
        assert_eq!(request(&snap, "text rf3 two words\nand a line"), Some(Request::SetText(id(3), "two words\nand a line".into())));
        assert_eq!(request(&snap, "text rf3"), Some(Request::SetText(id(3), String::new())));
        assert_eq!(request(&snap, "select rf3 1 4"), Some(Request::Select(id(3), 1, 4)));
        assert_eq!(request(&snap, "scroll rf2"), Some(Request::ScrollIntoView(id(2))));
        assert_eq!(request(&snap, "click rf99"), None);
        assert_eq!(request(&snap, "fly rf2"), None);
        assert_eq!(request(&snap, ""), None);
    }

    #[test]
    fn the_page_shows_the_canvas_window() {
        let mut b = named(item(2, Some(1), "button", &[]), "OK");
        b.actions = vec!["click"];
        let s = || snap(vec![item(1, None, "group", &[2]), b.clone()], None);
        let mut page = Page::new("app");
        assert!(page.request("click rf2").is_none());
        // the canvas is window 7; window 3 (not on the page) is left out
        assert!(page.update(Update::Native(7, Native::Web)).is_empty());
        assert!(page.update(Update::Snapshot(3, s())).is_empty());
        let built = page.update(Update::Snapshot(7, s()));
        assert!(matches!(built.first(), Some(Op::New { parent: None, .. })), "{built:?}");
        assert_eq!(page.request("click rf2"), Some((7, Request::Click(id(2)))));
        // the same tree again: nothing to do
        assert!(page.update(Update::Snapshot(7, s())).is_empty());
        assert!(page.update(Update::Snapshot(3, snap(vec![item(1, None, "list", &[])], None))).is_empty());
        // the window closes: the copy goes
        assert_eq!(page.update(Update::Close(7)), vec![Op::Clear]);
        assert!(page.request("click rf2").is_none());
        assert_eq!(page.update(Update::Quit), vec![Op::Clear]);
    }

    /// A password field is a password input in the page's copy, so the
    /// browser's password manager sees it; a readonly field is
    /// aria-readonly.
    #[test]
    fn password_inputs() {
        let mut pass = item(2, Some(1), "textbox", &[]);
        (pass.value, pass.actions, pass.protected) = (Some("\u{2022}\u{2022}".into()), vec!["edit"], true);
        let mut code = item(3, Some(1), "textbox", &[]);
        (code.value, code.actions, code.readonly) = (Some("1".into()), vec!["edit"], true);
        let s = snap(vec![item(1, None, "group", &[2, 3]), pass, code], None);
        let a = attrs(&s, s.get(id(2)).unwrap());
        assert_eq!(Tag::of(s.get(id(2)).unwrap()), Tag::Input);
        assert_eq!(get(&a, "type"), Some("password"));
        assert_eq!(get(&a, "value"), Some("\u{2022}\u{2022}"));
        let c = attrs(&s, s.get(id(3)).unwrap());
        assert_eq!((get(&c, "type"), get(&c, "aria-readonly")), (None, Some("true")));
    }
}
