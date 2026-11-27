//! The inspector's panel: what it shows (gathered through the protocol's
//! agent, as JSON) and the nodes that show it.

use crate::{ACTION_PREFIX, STYLE};
use renderfi::{Action, Builder, Error, NodeId, Ui, atoms};
use rf_inspect::{Agent, Json, Versions};
use rf_tool::Placement;
use std::collections::HashSet;

/// The shell of the panel. What is inside the tree, the tabs and the
/// content area is described again whenever it changes (`Ui::build`).
const MARKUP: &str = r##"
<box class="ins-outer">
  <box class="ins-window">
    <box class="ins-bar">
      <box class="ins-btn ins-pick" role="button" label="Pick an element in the app" on-click="rf-inspector:pick"><svg class="ins-pick-icon"/></box>
      <text class="ins-title">Inspector</text>
      <box class="ins-crumb-box"><text class="ins-crumb"></text></box>
      <box class="ins-btn ins-dock" role="button" label="Dock as a panel of the app" on-click="rf-inspector:dock"><text>Dock</text></box>
      <box class="ins-btn ins-detach" role="button" on-click="rf-inspector:detach"><text class="ins-detach-text">Detach</text></box>
      <box class="ins-btn ins-close" role="button" label="Close the inspector" on-click="rf-inspector:close"><text>×</text></box>
    </box>
    <box class="ins-tree" role="tree" label="Elements"/>
    <box class="ins-rule-line"/>
    <box class="ins-tabs" role="tablist"/>
    <box class="ins-panel"/>
  </box>
</box>"##;

const PICK_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 14 14"><path d="M1 1h9v2H3v7H1z" fill="#d8dbe0"/><path d="M5 5l8 3-3.4 1.2L8.4 13z" fill="#d8dbe0"/></svg>"##;
const ARROW_CLOSED: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path d="M2 0.5l4.5 3.5-4.5 3.5z" fill="#9aa0aa"/></svg>"##;
const ARROW_OPEN: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path d="M0.5 2h7l-3.5 4.5z" fill="#9aa0aa"/></svg>"##;

/// Most rows the tree shows (a tree opened all the way can have thousands).
const MAX_ROWS: usize = 800;

/// The layout values the Layout tab lists.
const LAYOUT_PROPS: [&str; 16] = ["display", "position", "flex-direction", "flex-wrap", "justify-content", "align-items", "align-self", "flex-grow", "flex-shrink", "flex-basis", "gap", "grid-template-columns", "grid-template-rows", "grid-column", "grid-row", "overflow"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Styles,
    Computed,
    Layout,
    Access,
    Props,
    Changes,
}

const TABS: [(Tab, &str); 6] = [(Tab::Styles, "Styles"), (Tab::Computed, "Computed"), (Tab::Layout, "Layout"), (Tab::Access, "Access"), (Tab::Props, "Props"), (Tab::Changes, "Changes")];

/// What a node of the panel does when it is clicked or edited. The node's
/// id is `ins-r<index>` into the list of these.
#[derive(Clone, Debug, PartialEq)]
enum Ref {
    /// A tree row: select the node (and mark it while hovered).
    Select(u64),
    /// A tree row's arrow: open or close.
    Toggle(u64),
    Tab(Tab),
    /// A declaration's checkbox.
    Check { style: String, name: String, disabled: bool },
    /// A declaration's value field.
    Value { style: String, name: String, important: bool },
    /// The "add property" field of a rule.
    Add { style: String },
    /// A property's value field (Props tab).
    Prop { node: u64, name: String },
    Revert(u64),
    RevertAll,
    /// Keep the overlay on the selected node.
    KeepOverlay,
}

/// One thing the user did in the panel: what, how ("click", "change",
/// "submit"), and the text of the field it came from.
pub(crate) struct Command {
    target: Option<Ref>,
    name: String,
    event: &'static str,
    text: String,
}

/// One row of the element tree.
struct Row {
    node: u64,
    depth: usize,
    tag: String,
    id: String,
    classes: String,
    snippet: String,
    children: u64,
}

#[derive(Clone, Copy)]
struct Nodes {
    outer: NodeId,
    panel: NodeId,
    tree: NodeId,
    tabs: NodeId,
    content: NodeId,
    crumb: NodeId,
    pick: NodeId,
    detach_text: NodeId,
}

#[derive(Default)]
pub(crate) struct View {
    nodes: Option<Nodes>,
    pub selected: Option<NodeId>,
    expanded: HashSet<u64>,
    tab: Tab,
    /// The versions of the app that are on show.
    pub seen: Versions,
    /// The pick the selection last followed.
    pub pick_seen: u64,
    /// Gather again at the next frame, whatever the versions say.
    pub dirty: bool,
    /// What was gathered is not in the nodes yet.
    changed: bool,
    /// Scroll the tree to the selected row at the next sync.
    reveal: bool,
    rows: Vec<Row>,
    crumb: String,
    /// The answer of the method the open tab shows, or why there is none.
    data: Json,
    error: Option<String>,
    /// More answers for the Layout tab: the computed style.
    computed: Json,
    edit_count: usize,
    refs: Vec<Ref>,
    /// The field being typed into and its text: a refresh must not put the
    /// old value back while the user types.
    typing: Option<(Ref, String)>,
    /// The field whose text the app did not take.
    bad: Option<Ref>,
    /// The tree row under the pointer.
    hover: Option<u64>,
    /// Keep the overlay on the selected node.
    keep: bool,
    /// The node marked in the app by the panel.
    marked: Option<u64>,
    /// What the toolbar shows.
    shown: (bool, bool),
}

fn obj(pairs: &[(&str, Json)]) -> Json {
    Json::obj(pairs.iter().cloned())
}

fn text_of(v: &Json) -> String {
    match v {
        Json::Str(s) => s.clone(),
        Json::Null => String::new(),
        other => other.to_string(),
    }
}

/// A number without a needless fraction.
fn num(v: f64) -> String {
    if (v - v.round()).abs() < 0.005 { format!("{}", v.round()) } else { format!("{v:.1}") }
}

/// The value of an attribute in `[name, value, ...]`.
fn attr<'a>(node: &'a Json, name: &str) -> &'a str {
    node.get("attributes").items().chunks(2).find(|c| c[0].as_str() == Some(name)).and_then(|c| c.get(1)).and_then(Json::as_str).unwrap_or("")
}

impl View {
    pub fn outer(&self) -> Option<NodeId> {
        self.nodes.map(|n| n.outer)
    }

    pub fn node(&self, part: &str) -> Option<NodeId> {
        let n = self.nodes?;
        Some(match part {
            "window" => n.outer,
            "panel" => n.panel,
            "tree" => n.tree,
            "tabs" => n.tabs,
            "content" => n.content,
            _ => return None,
        })
    }

    /// Destroy the nodes in the UI they are in.
    pub fn forget(&mut self, ui: &mut Ui) {
        if let Some(n) = self.nodes.take()
            && ui.context().node(n.outer).is_some()
        {
            let _ = ui.destroy(n.outer);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, on: bool) {
        if let Some(n) = self.nodes {
            let _ = ui.set(n.outer, "display", if on { "flex" } else { "none" });
        }
    }

    /// The nodes, made in `ui` if they are not there yet: as a panel
    /// inside `parent`, or as the root of the inspector's own UI.
    pub fn build(&mut self, ui: &mut Ui, parent: Option<NodeId>, window: bool) -> Result<(), Error> {
        if self.nodes.is_none_or(|n| ui.context().node(n.outer).is_none()) {
            if !ui.stylesheet_names().any(|n| n == "rf-inspector") {
                ui.set_stylesheet("rf-inspector", STYLE).map_err(|_| Error::InvalidArgument("the inspector stylesheet does not parse"))?;
            }
            let outer = ui.load_markup(MARKUP).map_err(|_| Error::InvalidArgument("the inspector markup does not load"))?;
            match parent {
                Some(parent) => {
                    ui.add_class(outer, "ins-docked")?;
                    ui.append_child(parent, outer)?;
                }
                None => {
                    ui.add_class(outer, "ins-overlay")?;
                    ui.set_root(outer)?;
                }
            }
            let part = |class: &str| ui.find_by_class(class).into_iter().find(|&n| ui.context().tree().is_ancestor(outer, n)).ok_or(Error::InvalidArgument("a part of the inspector is missing"));
            let nodes = Nodes { outer, panel: part("ins-window")?, tree: part("ins-tree")?, tabs: part("ins-tabs")?, content: part("ins-panel")?, crumb: part("ins-crumb")?, pick: part("ins-pick")?, detach_text: part("ins-detach-text")? };
            ui.set(part("ins-pick-icon")?, "src", PICK_ICON)?;
            self.nodes = Some(nodes);
            self.changed = true;
        }
        let outer = self.nodes.expect("just made").outer;
        if parent.is_none() {
            ui.set_class(outer, "ins-own", window)?;
        }
        self.show(ui, true);
        Ok(())
    }

    /// Select a node and open the tree down to it.
    pub fn select(&mut self, app: &Ui, node: Option<NodeId>) {
        let node = node.filter(|n| app.context().node(*n).is_some());
        self.selected = node;
        let mut cur = node.and_then(|n| app.context().node(n)).and_then(|n| n.parent);
        while let Some(p) = cur {
            self.expanded.insert(p.0);
            cur = app.context().node(p).and_then(|n| n.parent);
        }
        (self.dirty, self.reveal) = (true, true);
    }

    /// The panel closes: nothing stays marked in the app.
    pub fn end(&mut self, agent: &mut Agent, app: &mut Ui) {
        (self.hover, self.keep, self.marked) = (None, false, None);
        let _ = agent.call(app, "Overlay.hideHighlight", &Json::Null);
    }

    /// A pick left its mark on `node`: it is the panel's to take away now.
    pub fn picked(&mut self, node: Option<NodeId>) {
        self.marked = node.map(|n| n.0);
    }

    // ---- what the user did -------------------------------------------------------------

    /// The actions of the UI the panel is in, as commands (with the text
    /// of the field each came from).
    pub fn commands(&self, ui: &Ui, actions: &[Action]) -> Vec<Command> {
        let mut out = Vec::new();
        for a in actions {
            let Some(name) = a.name.strip_prefix(ACTION_PREFIX) else { continue };
            let id = ui.get(a.node, atoms::ID).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            let target = id.strip_prefix("ins-r").and_then(|k| k.parse::<usize>().ok()).and_then(|k| self.refs.get(k)).cloned();
            let text = ui.get(a.node, atoms::TEXT).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            out.push(Command { target, name: name.to_string(), event: a.event, text });
        }
        out
    }

    /// The tree row under the pointer of the UI the panel is in.
    pub fn hover_target(&self, ui: &Ui) -> Option<u64> {
        let mut cur = ui.hovered();
        while let Some(n) = cur {
            let id = ui.get(n, atoms::ID).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            if let Some(Ref::Select(node)) = id.strip_prefix("ins-r").and_then(|k| k.parse::<usize>().ok()).and_then(|k| self.refs.get(k)) {
                return Some(*node);
            }
            cur = ui.context().node(n).and_then(|x| x.parent);
        }
        None
    }

    /// The row under the pointer marks its node in the app.
    pub fn set_hover(&mut self, agent: &mut Agent, app: &mut Ui, hover: Option<u64>) {
        self.hover = hover;
        self.mark(agent, app);
    }

    /// Mark in the app what the panel points at: the hovered row's node,
    /// else the selected node while the overlay is kept on. (While picking,
    /// the pick marks the node under the pointer itself.)
    fn mark(&mut self, agent: &mut Agent, app: &mut Ui) {
        if agent.pick_mode() {
            self.marked = None;
            return;
        }
        let want = self.hover.or(self.selected.filter(|_| self.keep).map(|n| n.0));
        if want != self.marked {
            self.marked = want;
            let _ = match want {
                Some(node) => agent.call(app, "Overlay.highlightNode", &obj(&[("nodeId", node.into())])),
                None => agent.call(app, "Overlay.hideHighlight", &Json::Null),
            };
        }
    }

    /// Do what the user asked for. Everything that touches the app is a
    /// call of the protocol. Returns true when the panel should close.
    pub fn run(&mut self, agent: &mut Agent, place: &mut Placement, app: &mut Ui, commands: Vec<Command>) -> bool {
        let mut close = false;
        for c in commands {
            self.dirty = true;
            match (c.name.as_str(), c.target, c.event) {
                ("close", _, "click") => close = true,
                ("detach", _, "click") => place.detach(),
                ("dock", _, "click") => place.ask_panel(),
                ("pick", _, "click") => {
                    let on = !agent.pick_mode();
                    agent.set_pick_mode(app, on);
                    self.marked = None;
                }
                ("do", Some(Ref::Select(node)), "click") => self.select(app, Some(NodeId(node))),
                ("do", Some(Ref::Toggle(node)), "click") => {
                    if !self.expanded.remove(&node) {
                        self.expanded.insert(node);
                    }
                }
                ("do", Some(Ref::Tab(tab)), "click") => self.tab = tab,
                ("do", Some(Ref::Check { style, name, disabled }), "click") => {
                    let _ = agent.call(app, "CSS.toggleProperty", &obj(&[("styleId", style.into()), ("name", name.into()), ("disabled", (!disabled).into())]));
                }
                ("do", Some(field @ Ref::Value { .. }), "change") => {
                    let Ref::Value { style, name, important } = &field else { unreachable!() };
                    let set = agent.call(app, "CSS.setProperty", &obj(&[("styleId", style.as_str().into()), ("name", name.as_str().into()), ("value", c.text.trim().into()), ("important", (*important).into())]));
                    self.bad = set.is_err().then(|| field.clone());
                    self.typing = Some((field, c.text));
                }
                ("do", Some(field @ Ref::Add { .. }), event @ ("change" | "submit")) => {
                    let Ref::Add { style } = &field else { unreachable!() };
                    if event == "change" {
                        self.typing = Some((field, c.text));
                        continue;
                    }
                    // "name: value" (a ';' at the end is fine)
                    let set = match c.text.trim().trim_end_matches(';').split_once(':') {
                        Some((name, value)) => agent.call(app, "CSS.setProperty", &obj(&[("styleId", style.as_str().into()), ("name", name.trim().into()), ("value", value.trim().into())])).map(drop).map_err(|e| e.message),
                        None => Err("write a name, a colon and a value".into()),
                    };
                    (self.typing, self.bad) = match set {
                        Ok(()) => (None, None),
                        Err(_) => (Some((field.clone(), c.text)), Some(field)),
                    };
                }
                ("do", Some(field @ Ref::Prop { .. }), event @ ("change" | "submit")) => {
                    let Ref::Prop { node, name } = &field else { unreachable!() };
                    if event == "change" {
                        self.typing = Some((field, c.text));
                        continue;
                    }
                    let set = agent.call(app, "Renderfi.setProperty", &obj(&[("nodeId", (*node).into()), ("name", name.as_str().into()), ("value", c.text.as_str().into())]));
                    (self.typing, self.bad) = match set {
                        Ok(_) => (None, None),
                        Err(_) => (Some((field.clone(), c.text)), Some(field)),
                    };
                }
                ("do", Some(Ref::Revert(edit)), "click") => {
                    let _ = agent.call(app, "CSS.revertEdit", &obj(&[("editId", edit.into())]));
                }
                ("do", Some(Ref::RevertAll), "click") => {
                    let _ = agent.call(app, "CSS.revertAll", &Json::Null);
                }
                ("do", Some(Ref::KeepOverlay), "click") => {
                    self.keep = !self.keep;
                    self.mark(agent, app);
                }
                _ => {}
            }
        }
        close
    }

    // ---- what the app shows --------------------------------------------------------------

    /// Ask the agent for everything the panel shows now.
    pub fn gather(&mut self, agent: &mut Agent, app: &mut Ui, docked: bool) {
        self.seen = agent.versions(app);
        self.dirty = false;
        self.changed = true;
        // the selected node may be gone
        if self.selected.is_none_or(|n| app.context().node(n).is_none()) {
            self.selected = app.context().root();
        }
        // a panel of the app leaves its own nodes out of the tree
        let skip = self.nodes.map(|n| n.outer.0).filter(|_| docked);
        self.rows.clear();
        if let Some(root) = app.context().root()
            && let Ok(j) = agent.call(app, "DOM.describeNode", &obj(&[("nodeId", root.0.into())]))
        {
            self.expanded.insert(root.0);
            self.add_rows(agent, app, j.get("node"), 0, skip);
        }
        let Some(node) = self.selected else {
            (self.crumb, self.data, self.error) = (String::new(), Json::Null, Some("nothing is selected".into()));
            return;
        };
        let id = obj(&[("nodeId", node.0.into())]);
        let mut call = |method: &str, params: &Json| agent.call(app, method, params).map_err(|e| e.message);
        self.crumb = match call("DOM.describeNode", &id) {
            Ok(j) => {
                let n = j.get("node");
                let (b, s) = (n.get("bounds").items(), n.get("source"));
                let size = if b.len() == 4 { format!("  {} x {}", num(b[2].as_f64().unwrap_or(0.0)), num(b[3].as_f64().unwrap_or(0.0))) } else { String::new() };
                let place = match (s.get("file").as_str(), s.get("line").as_u64()) {
                    (Some(f), Some(l)) => format!("  {f}:{l}"),
                    (None, Some(l)) => format!("  markup:{l}"),
                    _ => String::new(),
                };
                format!("{}{size}{place}", label(n))
            }
            Err(_) => String::new(),
        };
        self.edit_count = call("CSS.getEdits", &Json::Null).map_or(0, |j| j.get("edits").items().len());
        self.computed = Json::Null;
        let data = match self.tab {
            Tab::Styles => call("CSS.getMatchedStylesForNode", &id),
            Tab::Computed => call("CSS.getComputedStyleForNode", &id),
            Tab::Layout => {
                self.computed = call("CSS.getComputedStyleForNode", &id).unwrap_or_default();
                call("DOM.getBoxModel", &id)
            }
            Tab::Access => call("Accessibility.getPartialAXTree", &id),
            Tab::Props => call("Renderfi.getProperties", &id),
            Tab::Changes => call("CSS.getEdits", &Json::Null).and_then(|mut edits| {
                edits.set("diff", call("CSS.exportDiff", &Json::Null)?.get("text").clone());
                Ok(edits)
            }),
        };
        (self.data, self.error) = match data {
            Ok(j) => (j, None),
            Err(e) => (Json::Null, Some(e)),
        };
        self.mark(agent, app);
    }

    /// The row of `node` (as `DOM.describeNode` gives it) and, when it is
    /// open, the rows of what is inside it.
    fn add_rows(&mut self, agent: &mut Agent, app: &mut Ui, node: &Json, depth: usize, skip: Option<u64>) {
        let Some(id) = node.get("nodeId").as_u64().filter(|id| Some(*id) != skip) else { return };
        if self.rows.len() >= MAX_ROWS {
            return;
        }
        let children = node.get("childNodeCount").as_u64().unwrap_or(0);
        let snippet: String = attr(node, "text").chars().take(48).collect();
        self.rows.push(Row { node: id, depth, tag: text_of(node.get("nodeName")), id: attr(node, "id").to_string(), classes: attr(node, "class").to_string(), snippet, children });
        if children == 0 || !self.expanded.contains(&id) {
            return;
        }
        let Ok(inside) = agent.call(app, "DOM.requestChildNodes", &obj(&[("nodeId", id.into())])) else { return };
        for child in inside.get("nodes").items() {
            self.add_rows(agent, app, child, depth + 1, skip);
        }
    }

    // ---- the nodes ---------------------------------------------------------------------------

    /// Make the nodes show what was gathered. True if something changed.
    pub fn sync(&mut self, ui: &mut Ui, window: bool, picking: bool) -> bool {
        let Some(n) = self.nodes else { return false };
        if !self.changed && self.shown == (window, picking) {
            return false;
        }
        (self.changed, self.shown) = (false, (window, picking));
        // nobody types any more: the fields show the app's values again
        if ui.editing().is_none() {
            (self.typing, self.bad) = (None, None);
        }
        let _ = ui.set(n.crumb, atoms::TEXT, self.crumb.as_str());
        let _ = ui.set(n.detach_text, atoms::TEXT, if window { "Attach" } else { "Detach" });
        let _ = ui.set_class(n.pick, "on", picking);
        let mut refs: Vec<Ref> = Vec::new();
        let selected = self.selected.map(|s| s.0);
        ui.build(n.tree, |b| self.tree(b, &mut refs, selected));
        ui.build(n.tabs, |b| {
            for (tab, name) in TABS {
                let title = if tab == Tab::Changes && self.edit_count > 0 { format!("{name} ({})", self.edit_count) } else { name.to_string() };
                let class = if tab == self.tab { "ins-tab on" } else { "ins-tab" };
                refs.push(Ref::Tab(tab));
                b.node("box").key(name).class(class).id(&format!("ins-r{}", refs.len() - 1)).set("role", "tab").on_click("rf-inspector:do").children(|b| {
                    b.text(&title);
                });
            }
        });
        let j = &self.data;
        ui.build(n.content, |b| match (&self.error, self.tab) {
            (Some(e), _) => {
                b.text(e).class("ins-empty");
            }
            (None, Tab::Styles) => self.styles(b, &mut refs, j),
            (None, Tab::Computed) => key_values(b, j.get("computedStyle").items().iter().map(|p| (text_of(p.get("name")), text_of(p.get("value")), false))),
            (None, Tab::Layout) => self.layout(b, &mut refs, j),
            (None, Tab::Access) => access(b, j),
            (None, Tab::Props) => self.props(b, &mut refs, j),
            (None, Tab::Changes) => changes(b, &mut refs, j),
        });
        self.refs = refs;
        if std::mem::take(&mut self.reveal)
            && let Some(k) = self.refs.iter().position(|r| Some(r) == selected.map(Ref::Select).as_ref())
            && let Some(row) = ui.find(&format!("ins-r{k}"))
        {
            ui.scroll_into_view(row, Default::default());
        }
        true
    }

    /// The element tree: one row per node, indented.
    fn tree(&self, b: &mut Builder, refs: &mut Vec<Ref>, selected: Option<u64>) {
        for row in &self.rows {
            refs.push(Ref::Select(row.node));
            let select = refs.len() - 1;
            refs.push(Ref::Toggle(row.node));
            let toggle = refs.len() - 1;
            let class = if selected == Some(row.node) { "ins-row sel" } else { "ins-row" };
            let open = self.expanded.contains(&row.node);
            b.node("box").key(row.node).class(class).id(&format!("ins-r{select}")).set("role", "treeitem").on_click("rf-inspector:do").style(&format!("padding: 0 8 0 {}", 4 + row.depth * 12)).children(|b| {
                let arrow = b.node("box").key("arrow").class("ins-arrow");
                if row.children > 0 {
                    arrow.id(&format!("ins-r{toggle}")).on_click("rf-inspector:do").children(|b| {
                        b.node("svg").set("src", if open { ARROW_OPEN } else { ARROW_CLOSED });
                    });
                }
                b.text(&row.tag).key("tag").class("ins-tag");
                if !row.id.is_empty() {
                    b.text(&format!("#{}", row.id)).key("id").class("ins-id");
                }
                if !row.classes.is_empty() {
                    b.text(&format!(".{}", row.classes.split_whitespace().collect::<Vec<_>>().join("."))).key("class").class("ins-class");
                }
                if !row.snippet.is_empty() {
                    b.text(&format!("{:?}", row.snippet)).key("snip").class("ins-snip");
                }
            });
        }
        if self.rows.len() >= MAX_ROWS {
            b.text("... more nodes: close some rows to see them").class("ins-more");
        }
    }

    /// The text a field shows: what the user types into it now, else `value`.
    fn field_text<'a>(&'a self, field: &Ref, value: &'a str) -> &'a str {
        match &self.typing {
            Some((typing, text)) if typing == field => text,
            _ => value,
        }
    }

    /// A text field for `field`, showing `value`.
    fn field(&self, b: &mut Builder, refs: &mut Vec<Ref>, field: Ref, class: &str, value: &str, placeholder: &str) {
        let class = if self.bad.as_ref() == Some(&field) { format!("{class} bad") } else { class.to_string() };
        let text = self.field_text(&field, value).to_string();
        refs.push(field);
        b.node("input").key("field").class(&class).id(&format!("ins-r{}", refs.len() - 1)).set("text", text).set("placeholder", placeholder).set("on-change", "rf-inspector:do").set("on-submit", "rf-inspector:do");
    }

    /// One block of declarations: a rule, or the node's own values.
    fn style_block(&self, b: &mut Builder, refs: &mut Vec<Ref>, selector: &str, place: &str, style: &Json, key: &str) {
        let style_id = text_of(style.get("styleId"));
        b.node("box").key(key).class("ins-rule").children(|b| {
            b.node("box").key("head").class("ins-rule-head").children(|b| {
                b.text(&format!("{selector} {{")).class("ins-selector");
                b.node("box").class("ins-grow");
                b.text(place).class("ins-place");
            });
            for (i, p) in style.get("cssProperties").items().iter().enumerate() {
                let flag = |name: &str| p.get(name).as_bool() == Some(true);
                let (name, value) = (text_of(p.get("name")), text_of(p.get("value")));
                let (off, over, edited) = (flag("disabled"), flag("overridden"), !p.get("editId").is_null());
                let class = format!("ins-decl{}{}{}", if off { " off" } else { "" }, if over { " over" } else { "" }, if edited { " edited" } else { "" });
                b.node("box").key(format!("{name}/{i}")).class(&class).children(|b| {
                    refs.push(Ref::Check { style: style_id.clone(), name: name.clone(), disabled: off });
                    b.node("box").key("check").class(if off { "ins-check" } else { "ins-check on" }).id(&format!("ins-r{}", refs.len() - 1)).set("role", "checkbox").set("checked", !off).set("label", format!("use {name}")).on_click("rf-inspector:do");
                    b.text(&format!("{name}:")).key("name").class("ins-prop");
                    self.field(b, refs, Ref::Value { style: style_id.clone(), name: name.clone(), important: flag("important") }, "ins-value", &value, "");
                    if flag("important") {
                        b.text("!important").key("flag").class("ins-flag");
                    }
                    if over && !off {
                        b.node("box").key("strike").class("ins-strike");
                    }
                });
            }
            b.node("box").key("add").children(|b| self.field(b, refs, Ref::Add { style: style_id.clone() }, "ins-add", "", "add a property:  name: value"));
            b.text("}").key("end").class("ins-selector");
        });
    }

    /// The Styles tab: the node's own values, the matching rules (the
    /// strongest first), then what it inherits.
    fn styles(&self, b: &mut Builder, refs: &mut Vec<Ref>, j: &Json) {
        let place = |r: &Json| match (r.get("sourceURL").as_str(), r.get("line").as_u64(), r.get("styleSheetId").as_str()) {
            (Some(f), Some(l), _) => format!("{f}:{l}"),
            (None, _, Some(renderfi::TOOL_SHEET)) => "added here".to_string(),
            (None, Some(l), Some(s)) => format!("{s}:{l}"),
            (_, _, s) => s.unwrap_or("").to_string(),
        };
        let rule = |b: &mut Builder, refs: &mut Vec<Ref>, r: &Json, key: String| {
            let selector = match r.get("media").as_str() {
                Some(m) => format!("@media {m}  {}", text_of(r.get("selectorList").get("text"))),
                None => text_of(r.get("selectorList").get("text")),
            };
            self.style_block(b, refs, &selector, &place(r), r.get("style"), &key);
        };
        if !j.get("inlineStyle").is_null() {
            self.style_block(b, refs, "element.style", "", j.get("inlineStyle"), "own");
        }
        for r in j.get("matchedCSSRules").items().iter().rev() {
            rule(b, refs, r.get("rule"), text_of(r.get("rule").get("styleId")));
        }
        for (k, from) in j.get("inherited").items().iter().enumerate() {
            b.text(&format!("Inherited from {}", text_of(from.get("description")))).key(format!("from{k}")).class("ins-head");
            if !from.get("inlineStyle").is_null() {
                self.style_block(b, refs, "element.style", "", from.get("inlineStyle"), &format!("own{k}"));
            }
            for r in from.get("matchedCSSRules").items().iter().rev() {
                rule(b, refs, r.get("rule"), format!("{k}/{}", text_of(r.get("rule").get("styleId"))));
            }
        }
    }

    /// The Layout tab: the box model as nested boxes with their widths,
    /// the switch for the overlay, and the flex and grid values.
    fn layout(&self, b: &mut Builder, refs: &mut Vec<Ref>, j: &Json) {
        let m = j.get("model");
        let widths = |name: &str| -> Vec<String> { m.get(name).items().iter().map(|v| num(v.as_f64().unwrap_or(0.0))).collect() };
        let content: Vec<f64> = m.get("content").items().iter().filter_map(Json::as_f64).collect();
        let size = if content.len() == 8 { format!("{} x {}", num(content[4] - content[0]), num(content[5] - content[1])) } else { String::new() };
        // margin > border > padding > content: each box shows its four widths around the next
        fn ring(b: &mut Builder, levels: &[(&str, Vec<String>)], size: &str) {
            let Some(((name, w), rest)) = levels.split_first() else {
                b.node("box").key("content").class("ins-box content").children(|b| {
                    b.text(size);
                });
                return;
            };
            b.node("box").key(name).class(&format!("ins-box {name}")).children(|b| {
                b.text(name).key("name").class("ins-box-name");
                b.text(w.first().map_or("0", String::as_str)).key("top").class("ins-box-num");
                b.node("box").key("row").class("ins-box-row").children(|b| {
                    b.text(w.get(3).map_or("0", String::as_str)).key("left").class("ins-box-num");
                    ring(b, rest, size);
                    b.text(w.get(1).map_or("0", String::as_str)).key("right").class("ins-box-num");
                });
                b.text(w.get(2).map_or("0", String::as_str)).key("bottom").class("ins-box-num");
            });
        }
        ring(b, &[("margin", widths("marginWidths")), ("border", widths("borderWidths")), ("padding", widths("paddingWidths"))], &size);
        refs.push(Ref::KeepOverlay);
        b.node("box").key("actions").class("ins-actions").children(|b| {
            b.node("box").key("keep").class(if self.keep { "ins-btn on" } else { "ins-btn" }).id(&format!("ins-r{}", refs.len() - 1)).set("role", "button").on_click("rf-inspector:do").children(|b| {
                b.text(if self.keep { "Overlay stays on" } else { "Keep the overlay on" });
            });
        });
        b.text("Flex and grid").key("head").class("ins-head");
        let values = self.computed.get("computedStyle").items().iter().filter(|p| LAYOUT_PROPS.contains(&p.get("name").as_str().unwrap_or(""))).map(|p| (text_of(p.get("name")), text_of(p.get("value")), false));
        key_values(b, values);
    }

    /// The Props tab: the properties of the node's type (not the styles),
    /// each in a field. Enter sets it.
    fn props(&self, b: &mut Builder, refs: &mut Vec<Ref>, j: &Json) {
        let node = j.get("nodeId").as_u64().unwrap_or(0);
        let kind = if j.get("native").as_bool() == Some(true) { "a native widget" } else { "a node" };
        b.text(&format!("<{}>  {kind}. Enter sets a value.", text_of(j.get("type")))).key("head").class("ins-head");
        let styles = ["Layout", "Flex", "Grid", "Appearance", "Text", "Animation", "Scrolling"];
        for p in j.get("properties").items().iter().filter(|p| !styles.contains(&p.get("category").as_str().unwrap_or(""))) {
            let name = text_of(p.get("name"));
            let set = p.get("isSet").as_bool() == Some(true);
            b.node("box").key(&name).class("ins-kv").children(|b| {
                b.text(&name).key("name").class(if set { "ins-key set" } else { "ins-key" });
                self.field(b, refs, Ref::Prop { node, name: name.clone() }, "ins-value", &text_of(p.get("value")), &text_of(p.get("kind")));
            });
        }
    }
}

/// A node as `type#id.class`.
fn label(node: &Json) -> String {
    let mut out = text_of(node.get("nodeName"));
    if !attr(node, "id").is_empty() {
        out.push_str(&format!("#{}", attr(node, "id")));
    }
    for class in attr(node, "class").split_whitespace() {
        out.push_str(&format!(".{class}"));
    }
    out
}

/// Rows of a name and a value (the name is marked when `set`).
fn key_values(b: &mut Builder, rows: impl Iterator<Item = (String, String, bool)>) {
    for (name, value, set) in rows {
        b.node("box").key(&name).class("ins-kv").children(|b| {
            b.text(&name).class(if set { "ins-key set" } else { "ins-key" });
            b.text(&value).class("ins-val");
        });
    }
}

/// The Access tab: the node as a screen reader gets it.
fn access(b: &mut Builder, j: &Json) {
    let Some(a) = j.get("nodes").items().first() else {
        b.text("The node is not in the accessibility tree.").class("ins-empty");
        return;
    };
    let list = |v: &Json| v.items().iter().map(text_of).collect::<Vec<_>>().join(", ");
    let bounds = a.get("bounds").items().iter().map(|v| num(v.as_f64().unwrap_or(0.0))).collect::<Vec<_>>().join(" ");
    let rows = [("role", text_of(a.get("role"))), ("name", text_of(a.get("name"))), ("value", text_of(a.get("value"))), ("description", text_of(a.get("description"))), ("states", list(a.get("states"))), ("actions", list(a.get("actions"))), ("bounds", bounds), ("children", a.get("childIds").items().len().to_string())];
    key_values(b, rows.into_iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.to_string(), v, false)));
}

/// The Changes tab: the live edits, each with a way back, and the diff.
fn changes(b: &mut Builder, refs: &mut Vec<Ref>, j: &Json) {
    let edits = j.get("edits").items();
    if edits.is_empty() {
        b.text("No live edits. Change a value in Styles: it applies at once and is listed here.").class("ins-empty");
        return;
    }
    let mut button = |b: &mut Builder, key: String, target: Ref, title: &str| {
        refs.push(target);
        b.node("box").key(key).class("ins-btn").id(&format!("ins-r{}", refs.len() - 1)).set("role", "button").on_click("rf-inspector:do").children(|b| {
            b.text(title);
        });
    };
    b.node("box").key("all").class("ins-actions").children(|b| button(b, "revert-all".into(), Ref::RevertAll, "Revert all"));
    for e in edits {
        let id = e.get("editId").as_u64().unwrap_or(0);
        let what = if e.get("disabled").as_bool() == Some(true) { "off".to_string() } else { text_of(e.get("value")) };
        let place = e.get("selector").as_str().map(str::to_string).unwrap_or_else(|| "element.style".into());
        b.node("box").key(format!("edit{id}")).class("ins-kv").children(|b| {
            b.text(&format!("{place} {{ {}: {what} }}", text_of(e.get("name")))).class("ins-val");
            button(b, "revert".into(), Ref::Revert(id), "Revert");
        });
    }
    b.text("As a CSS diff").key("head").class("ins-head");
    for (i, line) in text_of(j.get("diff")).lines().enumerate() {
        let class = match line.chars().next() {
            Some('+') => "ins-diff add",
            Some('-') => "ins-diff del",
            Some('/') => "ins-diff note",
            _ => "ins-diff",
        };
        b.text(line).key(format!("diff{i}")).class(class);
    }
}

