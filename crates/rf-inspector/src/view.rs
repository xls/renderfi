//! The inspector's panel: what it shows (gathered through the protocol's
//! agent, as JSON) and the nodes that show it.

use crate::{ACTION_PREFIX, STYLE};
use renderfi::{Action, Builder, Error, Input, Modifiers, NodeId, PointerButton, STYLE_CATEGORIES, Ui, atoms};
use crate::link::{Ancestor, Link};

mod bindings;
mod panels;
use bindings::SigView;
use rf_inspect::{Json, Versions};
use rf_tool::Placement;
use std::collections::HashSet;

/// The shell of the panel. What is inside the tree, the tabs and the
/// content area is described again whenever it changes (`Ui::build`).
const MARKUP: &str = r##"
<box class="ins-outer">
  <box class="ins-window">
    <box class="ins-bar">
      <box class="ins-btn ins-pick" role="button" label="Pick an element in the app" on-click="rf-inspector:pick"><svg class="ins-pick-icon"/></box>
      <box class="ins-btn ins-edit" role="button" label="Edit the layout of the app" on-click="rf-inspector:edit"><text>Edit</text></box>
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
    /// The signals: their values, and who reads them.
    Signals,
    /// The texts of the language keys in every language (Translations).
    Lang,
    /// What can be inserted (only while the layout editor is on).
    Palette,
    Changes,
    /// The transitions and animations that run, and their clock.
    Animations,
    /// The app's log lines, and a line to type protocol calls and selectors into.
    Console,
}

const TABS: [(Tab, &str); 11] = [
    (Tab::Styles, "Styles"),
    (Tab::Computed, "Computed"),
    (Tab::Layout, "Layout"),
    (Tab::Access, "Access"),
    (Tab::Props, "Props"),
    (Tab::Signals, "Signals"),
    (Tab::Lang, "Lang"),
    (Tab::Palette, "Palette"),
    (Tab::Changes, "Changes"),
    (Tab::Animations, "Animations"),
    (Tab::Console, "Console"),
];

/// Most signals one list of the Signals tab shows.
const MAX_SIGNALS: usize = 200;

/// Most keys the Lang tab lists.
const MAX_KEYS: usize = 400;


/// What a node of the panel does when it is clicked or edited. The node's
/// id is `ins-r<index>` into the list of these.
#[derive(Clone, Debug, PartialEq)]
enum Ref {
    /// A tree row: select the node (and mark it while hovered).
    Select(u64),
    /// A tree row's arrow: open or close.
    Toggle(u64),
    /// A tree row of a part inside a native widget (its part id).
    SelectPart(String),
    TogglePart(String),
    /// A property field of the selected part: Enter sets it.
    RegionProp { part: String, name: String },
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
    /// A button of the layout editor: `delete`, `duplicate`, `unwrap`,
    /// `wrap-row`, `wrap-column`, `wrap-grid`, `save`, `revert`, `undo`, `redo`.
    Op(&'static str),
    /// An attribute's field (Props while editing): Enter sets it.
    Attr { node: u64, name: String },
    /// A click that gives an attribute this value (`None`: takes it away).
    AttrSet { node: u64, name: String, value: Option<String> },
    /// A class's remove button: the class attribute without that class.
    Classes { node: u64, classes: String },
    /// The "add a class" field.
    ClassAdd { node: u64, classes: String },
    /// The "extract to class" field.
    Extract { node: u64 },
    /// The "save as component" field.
    Component { node: u64 },
    /// A palette entry: its markup.
    Palette(String),
    PaletteFilter,
    /// The "export to" field of a file that cannot be saved.
    Export { file: String },
    /// "Edit only this node": the property stops taking its text from its
    /// language key (the key goes, the text is the node's own).
    OwnText { node: u64, name: String },
    /// The language button: open or close the list of languages.
    LangMenu,
    /// Show this language in the app.
    UseLang(String),
    /// A key's text in one language (Lang tab): Enter sets it.
    Trans { code: String, key: String },
    /// A key in the list: show it at the top of the Lang tab.
    LangKey(String),
    LangSearch,
    /// Only the keys that the selected node and the nodes inside it use.
    LangSubtree,
    /// Animations: stop or run the clock.
    AnimPause,
    /// Animations: run the clock at this rate.
    AnimRate(f64),
    /// Animations: start again (a node's, or all).
    AnimReplay(Option<u64>),
    /// Animations: the scrubber (a click or drag moves the clock).
    AnimScrub,
    /// Animations: the rule an animation comes from (shows the node in Styles).
    AnimSource(u64),
    /// Console: show lines of this level and more serious (`None`: all).
    LogLevel(Option<renderfi::log::Level>),
    /// Console: the text filter.
    LogFilter,
    /// Console: forget the lines.
    LogClear,
    /// Console: the line to type into.
    Eval,
    /// Signals: the search field.
    SigSearch,
    /// Signals: open or close a group of paths.
    SigToggle(String),
    /// Show a signal (or a group) in the Signals tab, selected.
    SigSelect(String),
    /// Signals: the value field of a signal (Enter writes it).
    SigValue(String),
    /// Signals: the switch of a boolean; the value a click writes.
    SigBool(String, bool),
    /// Signals: a record or a list as JSON (Enter writes it).
    SigJson(String),
    /// Signals: take the last edit back.
    SigUndo,
    /// Signals: the values or the change log.
    SigView(SigView),
    /// Signals: stop or go on recording the change log.
    SigLogPause,
    /// Signals: forget the change log.
    SigLogClear,
}

/// One thing the user did in the panel: what, how ("click", "change",
/// "submit"), and the text of the field it came from.
pub(crate) struct Command {
    target: Option<Ref>,
    name: String,
    event: &'static str,
    text: String,
    /// The pointer in the window (clicks and drags).
    at: (f32, f32),
    mods: Modifiers,
    /// A drag: the tree row under the pointer, and how far down the row
    /// the pointer is (0 to 1).
    over_row: Option<(u64, f32)>,
    /// The pointer is over the inspector's panel.
    over_panel: bool,
    /// How far across its node the pointer is, 0 to 1 (the scrubber).
    frac: f32,
}

/// One row of the element tree.
struct Row {
    node: u64,
    /// A part inside the node (a native widget): its part id.
    part: Option<String>,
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
    edit: NodeId,
    detach_text: NodeId,
}

#[derive(Default)]
pub(crate) struct View {
    nodes: Option<Nodes>,
    pub selected: Option<NodeId>,
    /// A part of the selected node (a native widget), by part id.
    pub part: Option<String>,
    /// The part as `DOM.describeNode` gives it.
    part_data: Json,
    expanded: HashSet<u64>,
    expanded_parts: HashSet<String>,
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
    /// The tree row under the pointer: a node id, or a part id.
    hover: Option<String>,
    /// Keep the overlay on the selected node.
    keep: bool,
    /// The node (or part) marked in the app by the panel.
    marked: Option<String>,
    /// What the toolbar shows.
    shown: (bool, bool),
    /// The layout editor is on, and its state (`Editor.getState`).
    editing: bool,
    state: Json,
    /// The selected node's element as its file has it (`Editor.getSource`).
    source: Json,
    /// What the palette's filter field holds.
    filter: String,
    /// A drag in the tree: the row it is over, and where it would go
    /// (0 before, 1 into, 2 after).
    tree_drop: Option<(u64, u8)>,
    /// What an editor operation said when it could not be done.
    flash: Option<String>,
    /// The Lang tab: the languages (`Language.getLanguages`), the key on
    /// top with its row and the nodes that use it, the filter, and
    /// whether the list of languages is open.
    langs: Json,
    lang_key: Option<String>,
    lang_row: Json,
    lang_users: usize,
    /// The node whose own key was put on top last.
    lang_node: Option<u64>,
    lang_search: String,
    lang_subtree: bool,
    lang_open: bool,
    /// The Console tab: its lines, the number of the newest log line it
    /// has, the level and text filters, and a wish to show the newest line.
    console: Vec<panels::Line>,
    log_next: u64,
    log_level: Option<renderfi::log::Level>,
    log_text: String,
    console_end: bool,
    /// The selected node's bindings and handlers (`Signals.getBindings`),
    /// shown on the Props tab.
    bindings: Json,
    /// The Signals tab: search, open groups, selection, the change log.
    sig: bindings::SigState,
}

/// A text with `{name}` placeholders as pieces: (text, is a placeholder).
fn template_pieces(text: &str) -> Vec<(&str, bool)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|c| open + c) else { break };
        if open > 0 {
            out.push((&rest[..open], false));
        }
        out.push((&rest[open..=close], true));
        rest = &rest[close + 1..];
    }
    if !rest.is_empty() {
        out.push((rest, false));
    }
    out
}

/// Where a drop on a tree row goes, from how far down the row the pointer is.
fn drop_part(part: f32) -> u8 {
    if part < 0.3 {
        0
    } else if part > 0.7 {
        2
    } else {
        1
    }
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
            // (a built-in sheet: its rules are not page rules for the part report)
            ui.set_types_only_stylesheet("rf-inspector");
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
            let nodes = Nodes { outer, panel: part("ins-window")?, tree: part("ins-tree")?, tabs: part("ins-tabs")?, content: part("ins-panel")?, crumb: part("ins-crumb")?, pick: part("ins-pick")?, edit: part("ins-edit")?, detach_text: part("ins-detach-text")? };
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
    pub fn select(&mut self, link: &mut dyn Link, node: Option<NodeId>) {
        let path = node.and_then(|n| link.ancestors(n));
        self.select_path(node, path);
    }

    /// Select a node whose path to the root is known ([`Link::ancestors`]):
    /// `None` when the node is gone.
    pub fn select_path(&mut self, node: Option<NodeId>, path: Option<Vec<Ancestor>>) {
        let path = path.unwrap_or_default();
        self.selected = node.filter(|_| !path.is_empty());
        self.part = None;
        for (n, held) in &path {
            if Some(*n) != node {
                self.expanded.insert(n.0);
            }
            // a node a part holds shows under the part: the part opens too
            if let Some(part) = held {
                if let Some(owner) = part.split_once('/').and_then(|(o, _)| o.parse::<u64>().ok()) {
                    self.expanded.insert(owner);
                }
                self.open_part(part);
            }
        }
        (self.dirty, self.reveal) = (true, true);
    }

    /// Open the part `id` and the parts above it in the tree.
    fn open_part(&mut self, id: &str) {
        let mut at = id.len();
        while let Some(k) = id[..at].rfind('/') {
            self.expanded_parts.insert(id[..at].to_string());
            at = k;
        }
    }

    /// The panel closes: nothing stays marked in the app.
    pub fn end(&mut self, link: &mut dyn Link) {
        (self.hover, self.keep, self.marked) = (None, false, None);
        let _ = link.call("Overlay.hideHighlight", &Json::Null);
        self.mark_readers(link, Vec::new());
    }

    /// Select a part of `owner` (a part id), and open the tree down to it.
    pub fn select_part(&mut self, link: &mut dyn Link, owner: NodeId, part: &str) {
        self.select(link, Some(owner));
        self.expanded.insert(owner.0);
        // the parts above it in the tree open too
        if let Some(k) = part.rfind('/') {
            self.open_part(&part[..k]);
        }
        self.part = Some(part.to_string());
    }

    /// A pick left its mark on `node` (or a part): it is the panel's to take away now.
    pub fn picked(&mut self, node: Option<NodeId>, part: Option<&str>) {
        self.marked = part.map(str::to_string).or(node.map(|n| n.0.to_string()));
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
            let tree = ui.context().tree();
            let over_panel = self.nodes.is_some_and(|n| ui.hit_test(a.x, a.y).is_some_and(|hit| tree.is_ancestor(n.panel, hit)));
            // a drag: the tree row under the pointer
            let mut over_row = None;
            let mut cur = a.event.starts_with("drag").then_some(a.target);
            while let Some(n) = cur {
                if let (Some(Ref::Select(node)), Some(r)) = (self.ref_of(ui, n), ui.screen_rect(n)) {
                    over_row = Some((*node, ((a.y - r.y) / r.height.max(1.0)).clamp(0.0, 1.0)));
                    break;
                }
                cur = ui.context().node(n).and_then(|x| x.parent);
            }
            let frac = ui.screen_rect(a.node).map_or(0.0, |r| ((a.x - r.x) / r.width.max(1.0)).clamp(0.0, 1.0));
            out.push(Command { target, name: name.to_string(), event: a.event, text, at: (a.x, a.y), mods: a.mods, over_row, over_panel, frac });
        }
        out
    }

    /// What the panel's node `n` does (its id is `ins-r<index>`).
    fn ref_of(&self, ui: &Ui, n: NodeId) -> Option<&Ref> {
        let id = ui.get(n, atoms::ID).ok()?;
        self.refs.get(id.as_str()?.strip_prefix("ins-r")?.parse::<usize>().ok()?)
    }

    /// The tree row under the pointer of the UI the panel is in: a node
    /// id or a part id.
    pub fn hover_target(&self, ui: &Ui) -> Option<String> {
        let mut cur = ui.hovered();
        while let Some(n) = cur {
            match self.ref_of(ui, n) {
                Some(Ref::Select(node)) => return Some(node.to_string()),
                Some(Ref::SelectPart(id)) => return Some(id.clone()),
                _ => {}
            }
            cur = ui.context().node(n).and_then(|x| x.parent);
        }
        None
    }

    /// The row under the pointer marks its node in the app.
    pub fn set_hover(&mut self, link: &mut dyn Link, hover: Option<String>) {
        self.hover = hover;
        self.mark(link);
    }

    /// Mark in the app what the panel points at: the hovered row's node,
    /// else the selected node while the overlay is kept on. (While picking,
    /// the pick marks the node under the pointer itself.)
    fn mark(&mut self, link: &mut dyn Link) {
        if link.pick_mode() {
            self.marked = None;
            return;
        }
        // (while editing, the editor draws the selection itself)
        let chosen = self.part.clone().or(self.selected.map(|n| n.0.to_string()));
        let want = self.hover.clone().or(chosen.filter(|_| self.keep && !link.editing()));
        if want != self.marked {
            self.marked = want.clone();
            let _ = match want {
                // a node id is a number, a part id is text
                Some(id) => link.call("Overlay.highlightNode", &obj(&[("nodeId", id.parse::<u64>().map_or_else(|_| Json::from(id.as_str()), Json::from))])),
                None => link.call("Overlay.hideHighlight", &Json::Null),
            };
        }
    }

    /// Do what the user asked for. Everything that touches the app is a
    /// call of the protocol. Returns true when the panel should close.
    pub fn run(&mut self, link: &mut dyn Link, place: &mut Placement, commands: Vec<Command>) -> bool {
        let mut close = false;
        for c in commands {
            self.dirty = true;
            if c.event != "drag" {
                self.flash = None;
            }
            if link.editing() && self.run_edit(link, place, &c) {
                continue;
            }
            match (c.name.as_str(), c.target, c.event) {
                ("close", _, "click") => close = true,
                ("edit", _, "click") => {
                    let on = !link.editing();
                    let _ = link.call(if on { "Editor.enable" } else { "Editor.disable" }, &Json::Null);
                    if !on && self.tab == Tab::Palette {
                        self.tab = Tab::Styles;
                    }
                }
                ("detach", _, "click") => place.detach(),
                ("dock", _, "click") => place.ask_panel(),
                ("pick", _, "click") => {
                    let on = !link.pick_mode();
                    link.set_pick_mode(on);
                    self.marked = None;
                }
                ("do", Some(Ref::Select(node)), "click") => self.select(link, Some(NodeId(node))),
                ("do", Some(Ref::Toggle(node)), "click") => {
                    if !self.expanded.remove(&node) {
                        self.expanded.insert(node);
                    }
                }
                ("do", Some(Ref::SelectPart(id)), "click") => {
                    if let Some(owner) = id.split_once('/').and_then(|(n, _)| n.parse().ok()) {
                        self.select_part(link, NodeId(owner), &id);
                    }
                }
                ("do", Some(Ref::TogglePart(id)), "click") => {
                    if !self.expanded_parts.remove(&id) {
                        self.expanded_parts.insert(id);
                    }
                }
                ("do", Some(field @ Ref::RegionProp { .. }), event @ ("change" | "submit")) => {
                    let Ref::RegionProp { part, name } = &field else { unreachable!() };
                    if event == "change" {
                        self.typing = Some((field, c.text));
                        continue;
                    }
                    let set = link.call("Renderfi.setPartProperty", &obj(&[("partId", part.as_str().into()), ("name", name.as_str().into()), ("value", c.text.trim().into())]));
                    (self.typing, self.bad) = match set {
                        Ok(_) => (None, None),
                        Err(e) => {
                            self.flash = Some(e.message);
                            (Some((field.clone(), c.text)), Some(field))
                        }
                    };
                }
                ("do", Some(Ref::Tab(tab)), "click") => self.tab = tab,
                ("do", Some(Ref::Check { style, name, disabled }), "click") => {
                    let _ = link.call("CSS.toggleProperty", &obj(&[("styleId", style.into()), ("name", name.into()), ("disabled", (!disabled).into())]));
                }
                ("do", Some(field @ Ref::Value { .. }), "change") => {
                    let Ref::Value { style, name, important } = &field else { unreachable!() };
                    let set = link.call("CSS.setProperty", &obj(&[("styleId", style.as_str().into()), ("name", name.as_str().into()), ("value", c.text.trim().into()), ("important", (*important).into())]));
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
                        Some((name, value)) => link.call("CSS.setProperty", &obj(&[("styleId", style.as_str().into()), ("name", name.trim().into()), ("value", value.trim().into())])).map(drop).map_err(|e| e.message),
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
                    let set = link.call("Renderfi.setProperty", &obj(&[("nodeId", (*node).into()), ("name", name.as_str().into()), ("value", c.text.as_str().into())]));
                    (self.typing, self.bad) = match set {
                        Ok(done) => {
                            self.flash = done.get("warning").as_str().map(str::to_string);
                            (None, None)
                        }
                        Err(_) => (Some((field.clone(), c.text)), Some(field)),
                    };
                }
                ("do", Some(Ref::Revert(edit)), "click") => {
                    let _ = link.call("CSS.revertEdit", &obj(&[("editId", edit.into())]));
                }
                ("do", Some(Ref::RevertAll), "click") => {
                    let _ = link.call("CSS.revertAll", &Json::Null);
                }
                ("do", Some(Ref::KeepOverlay), "click") => {
                    self.keep = !self.keep;
                    self.mark(link);
                }
                // ---- translations ----
                ("do", Some(Ref::OwnText { node, name }), "click") => {
                    // the text in the field (being typed, or the language's)
                    let text = match &self.typing {
                        Some((Ref::Prop { node: n, name: m } | Ref::Attr { node: n, name: m }, t)) if *n == node && *m == name => t.trim().to_string(),
                        _ => self.data.get("properties").items().iter().find(|p| p.get("name").as_str() == Some(name.as_str())).map(|p| text_of(p.get("keyed").get("template")).to_string()).unwrap_or_default(),
                    };
                    let params = obj(&[("nodeId", node.into()), ("name", name.as_str().into()), ("value", text.into()), ("thisNode", true.into())]);
                    if let Err(e) = link.call("DOM.setAttributeValue", &params) {
                        self.flash = Some(e.message);
                    }
                    self.typing = None;
                }
                ("do", Some(Ref::LangMenu), "click") => self.lang_open = !self.lang_open,
                ("do", Some(Ref::UseLang(code)), "click") => {
                    let code = if code.is_empty() { Json::Null } else { code.into() };
                    if let Err(e) = link.call("Language.setLanguage", &obj(&[("code", code)])) {
                        self.flash = Some(e.message);
                    }
                    self.lang_open = false;
                    self.lang_node = None;
                }
                ("do", Some(field @ Ref::Trans { .. }), event @ ("change" | "submit")) => {
                    let Ref::Trans { code, key } = &field else { unreachable!() };
                    if event == "change" {
                        self.typing = Some((field, c.text));
                        continue;
                    }
                    let set = link.call("Language.setTranslation", &obj(&[("key", key.as_str().into()), ("text", c.text.as_str().into()), ("code", code.as_str().into())]));
                    (self.typing, self.bad) = match set {
                        Ok(done) => {
                            self.flash = done.get("warning").as_str().map(str::to_string);
                            (None, None)
                        }
                        Err(e) => {
                            self.flash = Some(e.message);
                            (Some((field.clone(), c.text)), Some(field))
                        }
                    };
                }
                ("do", Some(Ref::LangKey(key)), "click") => self.lang_key = Some(key),
                ("do", Some(field @ Ref::LangSearch), "change") => {
                    self.lang_search = c.text.clone();
                    self.typing = Some((field, c.text));
                }
                ("do", Some(Ref::LangSubtree), "click") => self.lang_subtree = !self.lang_subtree,
                // ---- animations ----
                ("do", Some(Ref::AnimPause), "click") => {
                    let paused = self.data.get("paused").as_bool() == Some(true);
                    self.anim_call(link, "Animation.pause", obj(&[("paused", (!paused).into())]));
                }
                ("do", Some(Ref::AnimRate(rate)), "click") => self.anim_call(link, "Animation.setPlaybackRate", obj(&[("playbackRate", rate.into())])),
                ("do", Some(Ref::AnimReplay(node)), "click") => self.anim_call(link, "Animation.replay", node.map_or_else(|| obj(&[]), |n| obj(&[("nodeId", n.into())]))),
                ("do", Some(Ref::AnimScrub), "click" | "drag-start" | "drag" | "drag-end") => self.scrub(link, c.frac),
                ("do", Some(Ref::AnimSource(node)), "click") => {
                    self.select(link, Some(NodeId(node)));
                    self.tab = Tab::Styles;
                }
                // ---- the console ----
                ("do", Some(Ref::LogLevel(level)), "click") => self.log_level = level,
                ("do", Some(field @ Ref::LogFilter), "change") => {
                    self.log_text = c.text.clone();
                    self.typing = Some((field, c.text));
                }
                ("do", Some(Ref::LogClear), "click") => {
                    let _ = link.call("Log.clear", &Json::Null);
                    self.console.clear();
                }
                ("do", Some(field @ Ref::Eval), "change") => self.typing = Some((field, c.text)),
                // ---- signals ----
                ("do", Some(field @ Ref::SigSearch), "change") => {
                    self.sig.search = c.text.clone();
                    self.typing = Some((field, c.text));
                }
                ("do", Some(Ref::SigToggle(g)), "click") => {
                    if !self.sig.closed.remove(&g) {
                        self.sig.closed.insert(g);
                    }
                }
                ("do", Some(Ref::SigSelect(path)), "click") => {
                    // a second click on the selected one lets it go
                    if self.tab == Tab::Signals && self.sig.selected.as_deref() == Some(path.as_str()) {
                        self.sig.selected = None;
                    } else {
                        self.show_signal(&path);
                    }
                }
                ("do", Some(field @ (Ref::SigValue(_) | Ref::SigJson(_))), "change") => self.typing = Some((field, c.text)),
                ("do", Some(field @ Ref::SigValue(_)), "submit") => {
                    let Ref::SigValue(path) = field.clone() else { unreachable!() };
                    match bindings::typed(&self.signal_value(&path), &c.text) {
                        Ok(v) => self.set_signal(link, field, &path, v, c.text),
                        Err(why) => {
                            self.flash = Some(why);
                            (self.typing, self.bad) = (Some((field.clone(), c.text)), Some(field));
                        }
                    }
                }
                ("do", Some(field @ Ref::SigJson(_)), "submit") => {
                    let Ref::SigJson(path) = field.clone() else { unreachable!() };
                    let text = c.text.trim().to_string();
                    self.set_signal(link, field, &path, Json::Str(text), c.text);
                }
                ("do", Some(field @ Ref::SigBool(..)), "click") => {
                    let Ref::SigBool(path, on) = field.clone() else { unreachable!() };
                    self.set_signal(link, field, &path, Json::Bool(on), String::new());
                }
                ("do", Some(Ref::SigUndo), "click") => {
                    if let Err(e) = link.call("Signals.undo", &Json::Null) {
                        self.flash = Some(e.message);
                    }
                }
                ("do", Some(Ref::SigView(v)), "click") => self.sig.view = v,
                ("do", Some(Ref::SigLogPause), "click") => {
                    let paused = self.sig.log.get("paused").as_bool() == Some(true);
                    let _ = link.call("Signals.pauseLog", &obj(&[("paused", (!paused).into())]));
                }
                ("do", Some(Ref::SigLogClear), "click") => {
                    let _ = link.call("Signals.clearLog", &Json::Null);
                }
                ("do", Some(Ref::Eval), "submit") => {
                    self.eval(link, &c.text);
                    self.typing = None;
                }
                _ => {}
            }
        }
        close
    }

    /// An editor call: what it answers, or `None` with the reason on show.
    fn edit_call(&mut self, link: &mut dyn Link, method: &str, params: &[(&str, Json)]) -> Option<Json> {
        match link.call(method, &obj(params)) {
            Ok(j) => {
                // (the change was made, but something may be lost: a placeholder)
                if let Some(warning) = j.get("warning").as_str() {
                    self.flash = Some(warning.to_string());
                }
                Some(j)
            }
            Err(e) => {
                self.flash = Some(e.message);
                None
            }
        }
    }

    /// The nodes the editor has selected, else the node the panel shows.
    fn edit_selection(&self) -> Vec<Json> {
        let chosen = self.state.get("selection").items();
        if chosen.is_empty() { self.selected.map(|n| Json::from(n.0)).into_iter().collect() } else { chosen.to_vec() }
    }

    /// The parent of a tree row's node, and the node of the row after it
    /// in the same parent.
    fn row_place(&self, node: u64) -> Option<(u64, Option<u64>)> {
        let k = self.rows.iter().position(|r| r.node == node && r.part.is_none())?;
        let depth = self.rows[k].depth;
        let parent = self.rows[..k].iter().rev().find(|r| r.depth + 1 == depth)?.node;
        // (parts are not markup: nothing goes before them)
        let next = self.rows[k + 1..].iter().take_while(|r| r.depth >= depth).find(|r| r.depth == depth && r.part.is_none()).map(|r| r.node);
        Some((parent, next))
    }

    /// What the user did in the panel while the layout editor is on.
    /// False: the command is not the editor's.
    fn run_edit(&mut self, link: &mut dyn Link, place: &Placement, c: &Command) -> bool {
        let text = c.text.trim();
        match (c.name.as_str(), c.target.clone(), c.event) {
            // the tree: a click selects in the editor (Shift and Ctrl add), a drag moves
            ("do", Some(Ref::Select(node)), "click") => {
                let mut nodes = if c.mods.shift || c.mods.ctrl { self.state.get("selection").items().to_vec() } else { Vec::new() };
                match nodes.iter().position(|n| n.as_u64() == Some(node)) {
                    Some(k) => drop(nodes.remove(k)),
                    None => nodes.push(node.into()),
                }
                self.edit_call(link, "Editor.select", &[("nodeIds", Json::Arr(nodes))]);
                self.select(link, Some(NodeId(node)));
            }
            ("do", Some(Ref::Select(_)), "drag-start" | "drag") => {
                let now = c.over_row.map(|(row, part)| (row, drop_part(part)));
                self.dirty = now != self.tree_drop;
                self.tree_drop = now;
                self.changed |= self.dirty;
            }
            ("do", Some(Ref::Select(_)), "drag-cancel") => self.tree_drop = None,
            ("do", Some(Ref::Select(node)), "drag-end") => {
                self.tree_drop = None;
                let Some((row, part)) = c.over_row.filter(|(row, _)| *row != node) else { return true };
                // the dragged row, or the whole selection when the row is part of it
                let chosen = self.state.get("selection").items();
                let nodes: Vec<Json> = if chosen.iter().any(|n| n.as_u64() == Some(node)) { chosen.to_vec() } else { vec![node.into()] };
                let (target, before) = match (drop_part(part), self.row_place(row)) {
                    (0, Some((parent, _))) => (parent, Some(row)),
                    (2, Some((parent, next))) => (parent, next),
                    _ => (row, None),
                };
                let method = if c.mods.ctrl { "DOM.copyTo" } else { "DOM.moveTo" };
                self.edit_call(link, method, &[("nodeIds", Json::Arr(nodes)), ("targetNodeId", target.into()), ("insertBeforeNodeId", before.unwrap_or(0).into())]);
                self.expanded.insert(target);
            }
            ("do", Some(Ref::Op(op)), "click") => {
                let nodes = Json::Arr(self.edit_selection());
                match op {
                    "delete" => self.edit_call(link, "DOM.removeNode", &[("nodeIds", nodes)]),
                    "duplicate" => self.edit_call(link, "Editor.duplicate", &[]),
                    "unwrap" => self.edit_call(link, "DOM.unwrapNode", &[("nodeId", nodes.items().first().cloned().unwrap_or_default())]),
                    "wrap-row" | "wrap-column" | "wrap-grid" => self.edit_call(link, "DOM.wrapNodes", &[("nodeIds", nodes), ("container", op.trim_start_matches("wrap-").into())]),
                    "save" => {
                        let saved = self.edit_call(link, "Editor.save", &[]);
                        // what could not be written, and why
                        let skipped: Vec<String> = saved.iter().flat_map(|j| j.get("skipped").items()).map(|k| format!("{} {}", text_of(k.get("file")), text_of(k.get("reason")))).collect();
                        if !skipped.is_empty() {
                            self.flash = Some(skipped.join("\n"));
                        }
                        saved
                    }
                    "revert" => self.edit_call(link, "Editor.revert", &[]),
                    "undo" => self.edit_call(link, "Editor.undo", &[]),
                    "redo" => self.edit_call(link, "Editor.redo", &[]),
                    _ => None,
                };
            }
            ("do", Some(field @ Ref::Attr { .. }), event @ ("change" | "submit")) => {
                let Ref::Attr { node, name } = &field else { unreachable!() };
                if event == "change" {
                    self.typing = Some((field, c.text.clone()));
                    return true;
                }
                let set = if text.is_empty() { self.edit_call(link, "DOM.removeAttribute", &[("nodeId", (*node).into()), ("name", name.as_str().into())]) } else { self.edit_call(link, "DOM.setAttributeValue", &[("nodeId", (*node).into()), ("name", name.as_str().into()), ("value", text.into())]) };
                (self.typing, self.bad) = match set {
                    Some(_) => (None, None),
                    None => (Some((field.clone(), c.text.clone())), Some(field)),
                };
            }
            ("do", Some(Ref::AttrSet { node, name, value }), "click") => {
                match value {
                    Some(v) => self.edit_call(link, "DOM.setAttributeValue", &[("nodeId", node.into()), ("name", name.into()), ("value", v.into())]),
                    None => self.edit_call(link, "DOM.removeAttribute", &[("nodeId", node.into()), ("name", name.into())]),
                };
            }
            ("do", Some(Ref::Classes { node, classes }), "click") => {
                if classes.is_empty() {
                    self.edit_call(link, "DOM.removeAttribute", &[("nodeId", node.into()), ("name", "class".into())]);
                } else {
                    self.edit_call(link, "DOM.setAttributeValue", &[("nodeId", node.into()), ("name", "class".into()), ("value", classes.into())]);
                }
            }
            ("do", Some(field @ (Ref::ClassAdd { .. } | Ref::Extract { .. } | Ref::Component { .. } | Ref::Export { .. })), event @ ("change" | "submit")) => {
                if event == "change" || text.is_empty() {
                    self.typing = Some((field, c.text.clone()));
                    return true;
                }
                let done = match &field {
                    Ref::ClassAdd { node, classes } => self.edit_call(link, "DOM.setAttributeValue", &[("nodeId", (*node).into()), ("name", "class".into()), ("value", format!("{classes} {text}").trim().into())]),
                    Ref::Extract { node } => self.edit_call(link, "CSS.extractClass", &[("nodeId", (*node).into()), ("className", text.trim_start_matches('.').into())]),
                    Ref::Component { node } => {
                        // "name", then the attributes that stay settable per instance
                        let mut words = text.split_whitespace();
                        let name = words.next().unwrap_or_default();
                        let made = self.edit_call(link, "Editor.saveAsComponent", &[("nodeId", (*node).into()), ("name", name.into()), ("props", Json::arr(words))]);
                        if let Some(n) = made.as_ref().and_then(|j| j.get("nodeId").as_u64()) {
                            self.select(link, Some(NodeId(n)));
                        }
                        made
                    }
                    Ref::Export { file } => self.edit_call(link, "Editor.export", &[("file", file.as_str().into()), ("path", text.into())]),
                    _ => None,
                };
                (self.typing, self.bad) = match done {
                    Some(_) => (None, None),
                    None => (Some((field.clone(), c.text.clone())), Some(field)),
                };
            }
            // the palette: a click arms an entry (the next click in the app places it); a drag carries it into the app
            ("do", Some(Ref::Palette(markup)), "click") => {
                if self.state.get("inserting").as_str() == Some(markup.as_str()) {
                    self.edit_call(link, "Editor.cancel", &[]);
                } else {
                    self.edit_call(link, "Editor.beginInsert", &[("markup", markup.into())]);
                }
            }
            ("do", Some(Ref::Palette(markup)), "drag-start") => drop(self.edit_call(link, "Editor.beginInsert", &[("markup", markup.into())])),
            ("do", Some(Ref::Palette(_)), event @ ("drag" | "drag-end")) => {
                // (its own window has its own coordinates: there only the click works)
                let (x, y) = c.at;
                if c.over_panel || place.mode() == rf_tool::Mode::Window {
                    if event == "drag-end" {
                        self.edit_call(link, "Editor.cancel", &[]);
                    }
                } else {
                    link.edit_event(&Input::PointerMove { x, y });
                    if event == "drag-end" {
                        link.edit_event(&Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
                        link.edit_event(&Input::PointerUp { x, y, button: PointerButton::Primary });
                    }
                }
                self.dirty = event == "drag-end";
            }
            ("do", Some(Ref::Palette(_)), "drag-cancel") => drop(self.edit_call(link, "Editor.cancel", &[])),
            ("do", Some(field @ Ref::PaletteFilter), "change") => {
                self.filter = c.text.clone();
                self.typing = Some((field, c.text.clone()));
            }
            _ => return false,
        }
        true
    }

    // ---- what the app shows --------------------------------------------------------------

    /// Ask the agent for everything the panel shows now.
    pub fn gather(&mut self, link: &mut dyn Link, docked: bool) {
        self.seen = link.versions();
        self.dirty = false;
        self.changed = true;
        // the layout editor: the panel shows the node the editor has selected
        self.editing = link.editing();
        self.state = if self.editing { link.call("Editor.getState", &Json::Null).unwrap_or_default() } else { Json::Null };
        if let Some(first) = self.state.get("selection").items().first().and_then(Json::as_u64)
            && !self.state.get("selection").items().iter().any(|n| n.as_u64() == self.selected.map(|s| s.0))
        {
            self.select(link, Some(NodeId(first)));
            self.dirty = false;
        }
        if !self.editing && self.tab == Tab::Palette {
            self.tab = Tab::Styles;
        }
        // the selected node may be gone (or out of the tree, kept for an undo)
        let root = link.root();
        let gone = self.selected.is_none_or(|n| link.ancestors(n).is_none_or(|p| p.last().map(|a| a.0) != root));
        if gone {
            self.selected = root;
        }
        // a panel of the app leaves its own nodes out of the tree
        let skip = self.nodes.map(|n| n.outer.0).filter(|_| docked);
        self.rows.clear();
        if let Some(root) = root
            && let Ok(j) = link.call("DOM.describeNode", &obj(&[("nodeId", root.0.into())]))
        {
            self.expanded.insert(root.0);
            self.add_rows(link, j.get("node"), 0, skip);
        }
        let Some(node) = self.selected else {
            (self.crumb, self.data, self.error) = (String::new(), Json::Null, Some("nothing is selected".into()));
            return;
        };
        let id = obj(&[("nodeId", node.0.into())]);
        // the bindings of the node (Props), the signals and their log (Signals)
        self.bindings = if self.tab == Tab::Props && self.part.is_none() { link.call("Signals.getBindings", &id).unwrap_or_default() } else { Json::Null };
        let signals = if self.tab == Tab::Signals {
            Some(self.gather_signals(link))
        } else {
            self.mark_readers(link, Vec::new());
            None
        };
        // a part of the node: what it is now (it may be gone: parts follow what is in view)
        self.part_data = Json::Null;
        if let Some(part) = self.part.clone() {
            match link.call("DOM.describeNode", &obj(&[("nodeId", part.as_str().into())])) {
                Ok(j) => self.part_data = j.get("node").clone(),
                Err(_) => self.part = None,
            }
        }
        let mut call = |method: &str, params: &Json| link.call(method, params).map_err(|e| e.message);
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
        if !self.part_data.is_null() {
            let p = &self.part_data;
            self.crumb = format!("{}  >>  {}#{}  (part)", self.crumb.split("  ").next().unwrap_or(""), text_of(p.get("kind")), text_of(p.get("id")));
        }
        self.edit_count = call("CSS.getEdits", &Json::Null).map_or(0, |j| j.get("edits").items().len());
        self.computed = Json::Null;
        self.source = if self.editing && self.tab == Tab::Props { call("Editor.getSource", &id).unwrap_or_default() } else { Json::Null };
        let data = match self.tab {
            Tab::Palette => call("Editor.getPalette", &Json::Null),
            Tab::Changes if self.editing => call("CSS.getEdits", &Json::Null).and_then(|mut edits| {
                let diff = call("Editor.diff", &Json::Null)?;
                edits.set("files", diff.get("files").clone()).set("notes", diff.get("notes").clone());
                Ok(edits)
            }),
            Tab::Styles => call("CSS.getMatchedStylesForNode", &id),
            Tab::Computed => call("CSS.getComputedStyleForNode", &id),
            Tab::Layout => {
                self.computed = call("CSS.getComputedStyleForNode", &id).unwrap_or_default();
                call("DOM.getBoxModel", &id)
            }
            Tab::Access => call("Accessibility.getPartialAXTree", &id),
            Tab::Props => call("Renderfi.getProperties", &id),
            Tab::Signals => signals.unwrap_or_else(|| Err("no signals".into())),
            Tab::Lang => {
                self.langs = call("Language.getLanguages", &Json::Null).unwrap_or_default();
                // a newly selected node with a language key: its key goes on top
                if self.lang_node != Some(node.0) {
                    self.lang_node = Some(node.0);
                    let props = call("Renderfi.getProperties", &id).unwrap_or_default();
                    if let Some(key) = props.get("properties").items().iter().find_map(|p| p.get("keyed").get("key").as_str()) {
                        self.lang_key = Some(key.to_string());
                    }
                }
                (self.lang_row, self.lang_users) = match &self.lang_key {
                    Some(key) => {
                        let rows = call("Language.getTable", &obj(&[("search", key.as_str().into())])).unwrap_or_default();
                        let row = rows.get("keys").items().iter().find(|r| r.get("key").as_str() == Some(key.as_str())).cloned().unwrap_or_default();
                        let users = call("Language.getKeyUsage", &obj(&[("key", key.as_str().into())])).map_or(0, |u| u.get("nodes").items().len());
                        (row, users)
                    }
                    None => (Json::Null, 0),
                };
                let mut params = obj(&[("search", self.lang_search.trim().into())]);
                if self.lang_subtree {
                    params.set("nodeId", node.0);
                }
                call("Language.getTable", &params)
            }
            Tab::Changes => call("CSS.getEdits", &Json::Null).and_then(|mut edits| {
                edits.set("diff", call("CSS.exportDiff", &Json::Null)?.get("text").clone());
                Ok(edits)
            }),
            Tab::Animations => call("Animation.getAnimations", &Json::Null),
            Tab::Console => self.take_log(link),
        };
        (self.data, self.error) = match data {
            Ok(j) => (j, None),
            Err(e) => (Json::Null, Some(e)),
        };
        self.mark(link);
    }

    /// The row of `node` (as `DOM.describeNode` gives it) and, when it is
    /// open, the rows of what is inside it.
    fn add_rows(&mut self, link: &mut dyn Link, node: &Json, depth: usize, skip: Option<u64>) {
        if self.rows.len() >= MAX_ROWS {
            return;
        }
        let children = node.get("childNodeCount").as_u64().unwrap_or(0);
        let snippet: String = attr(node, "text").chars().take(48).collect();
        // a part inside a native widget: its rows come from the part tree
        if node.get("virtual").as_bool() == Some(true) {
            let (Some(part), Some(owner)) = (node.get("partId").as_str(), node.get("ownerNodeId").as_u64()) else { return };
            self.rows.push(Row { node: owner, part: Some(part.to_string()), depth, tag: text_of(node.get("kind")), id: text_of(node.get("id")), classes: String::new(), snippet, children });
            if children == 0 || !self.expanded_parts.contains(part) {
                return;
            }
            let Ok(inside) = link.call("DOM.requestChildNodes", &obj(&[("nodeId", part.into())])) else { return };
            for child in inside.get("nodes").items() {
                self.add_rows(link, child, depth + 1, skip);
            }
            return;
        }
        let Some(id) = node.get("nodeId").as_u64().filter(|id| Some(*id) != skip) else { return };
        self.rows.push(Row { node: id, part: None, depth, tag: text_of(node.get("nodeName")), id: attr(node, "id").to_string(), classes: attr(node, "class").to_string(), snippet, children });
        if children == 0 || !self.expanded.contains(&id) {
            return;
        }
        let Ok(inside) = link.call("DOM.requestChildNodes", &obj(&[("nodeId", id.into())])) else { return };
        for child in inside.get("nodes").items() {
            self.add_rows(link, child, depth + 1, skip);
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
        let _ = ui.set_class(n.edit, "on", self.editing);
        let mut refs: Vec<Ref> = Vec::new();
        let selected = self.selected.map(|s| s.0);
        ui.build(n.tree, |b| self.tree(b, &mut refs, selected));
        ui.build(n.tabs, |b| {
            for (tab, name) in TABS.into_iter().filter(|(tab, _)| self.editing || *tab != Tab::Palette) {
                let dirty = self.state.get("dirty").as_bool() == Some(true);
                let title = match tab {
                    Tab::Changes if dirty => format!("{name} *"),
                    Tab::Changes if self.edit_count > 0 => format!("{name} ({})", self.edit_count),
                    _ => name.to_string(),
                };
                let class = if tab == self.tab { "ins-tab on" } else { "ins-tab" };
                refs.push(Ref::Tab(tab));
                b.node("box").key(name).class(class).id(&format!("ins-r{}", refs.len() - 1)).set("role", "tab").on_click("rf-inspector:do").children(|b| {
                    b.text(&title);
                });
            }
        });
        let j = &self.data;
        ui.build(n.content, |b| {
            if let Some(why) = &self.flash {
                b.text(why).key("flash").class("ins-flash");
            }
            match (&self.error, self.tab) {
            (Some(e), _) => {
                b.text(e).class("ins-empty");
            }
            (None, tab @ (Tab::Styles | Tab::Computed | Tab::Layout | Tab::Access | Tab::Props)) if !self.part_data.is_null() => self.part_tab(b, &mut refs, tab, j),
            (None, Tab::Props) if self.editing => {
                self.bindings(b, &mut refs);
                self.edit_props(b, &mut refs, j)
            }
            (None, Tab::Palette) => self.palette(b, &mut refs, j),
            (None, Tab::Changes) if self.editing => {
                edit_changes(self, b, &mut refs, j, &self.state);
                if !j.get("edits").items().is_empty() {
                    b.text("Live style edits").key("live").class("ins-head");
                    changes(b, &mut refs, j);
                }
            }
            (None, Tab::Styles) => self.styles(b, &mut refs, j),
            (None, Tab::Computed) => key_values(b, j.get("computedStyle").items().iter().map(|p| (text_of(p.get("name")), text_of(p.get("value")), false))),
            (None, Tab::Layout) => self.layout(b, &mut refs, j),
            (None, Tab::Access) => access(b, j),
            (None, Tab::Props) => {
                self.bindings(b, &mut refs);
                self.props(b, &mut refs, j)
            }
            (None, Tab::Signals) => self.signals_tab(b, &mut refs, j),
            (None, Tab::Lang) => self.translations(b, &mut refs, j),
            (None, Tab::Changes) => changes(b, &mut refs, j),
            (None, Tab::Animations) => self.animations(b, &mut refs, j),
            (None, Tab::Console) => self.console_tab(b, &mut refs),
            }
        });
        self.refs = refs;
        // the console shows its newest line
        if std::mem::take(&mut self.console_end)
            && self.tab == Tab::Console
            && let Some(last) = ui.find("ins-console-end")
        {
            ui.scroll_into_view(last, Default::default());
        }
        // a signal shown from a link: scroll to its row
        if std::mem::take(&mut self.sig.reveal)
            && self.tab == Tab::Signals
            && let Some(path) = self.sig.selected.clone()
            && let Some(k) = self.refs.iter().position(|r| *r == Ref::SigSelect(path.clone()))
            && let Some(row) = ui.find(&format!("ins-r{k}"))
        {
            ui.scroll_into_view(row, Default::default());
        }
        if std::mem::take(&mut self.reveal)
            && let Some(k) = self.refs.iter().position(|r| Some(r) == selected.map(Ref::Select).as_ref())
            && let Some(row) = ui.find(&format!("ins-r{k}"))
        {
            // the tree was opened down to the node just now: its row is
            // new or moved, so lay it out first (only on a new selection)
            let (w, h) = ui.viewport();
            if w > 0.0 && h > 0.0 {
                ui.update(w, h);
            }
            // a row that shows already stays where it is; another one
            // comes to the middle (not to the edge, under a scroll bar)
            let shows = match (ui.screen_rect(row), ui.screen_rect(n.tree)) {
                (Some(r), Some(t)) => r.y >= t.y && r.y + r.height <= t.y + t.height - 12.0,
                _ => false,
            };
            if !shows {
                ui.scroll_into_view(row, renderfi::ScrollIntoView { block: renderfi::ScrollAlign::Center, ..Default::default() });
            }
        }
        true
    }

    /// The element tree: one row per node, indented.
    fn tree(&self, b: &mut Builder, refs: &mut Vec<Ref>, selected: Option<u64>) {
        for row in &self.rows {
            if let Some(part) = &row.part {
                self.part_row(b, refs, row, part);
                continue;
            }
            refs.push(Ref::Select(row.node));
            let select = refs.len() - 1;
            refs.push(Ref::Toggle(row.node));
            let toggle = refs.len() - 1;
            let chosen = (selected == Some(row.node) && self.part.is_none()) || self.state.get("selection").items().iter().any(|n| n.as_u64() == Some(row.node));
            let drop = match self.tree_drop {
                Some((node, part)) if node == row.node => [" drop-before", " drop-in", " drop-after"][part as usize],
                _ => "",
            };
            let class = format!("ins-row{}{drop}", if chosen { " sel" } else { "" });
            let open = self.expanded.contains(&row.node);
            // while editing, a row can be dragged onto another
            let drag = if self.editing { "rf-inspector:do" } else { "" };
            b.node("box").key(row.node).class(&class).id(&format!("ins-r{select}")).set("role", "treeitem").set("on-drag", drag).on_click("rf-inspector:do").style(&format!("padding: 0 8 0 {}", 4 + row.depth * 12)).children(|b| {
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

    /// The tree row of a part inside a native widget: in italics, with
    /// its kind, id and label.
    fn part_row(&self, b: &mut Builder, refs: &mut Vec<Ref>, row: &Row, part: &str) {
        refs.push(Ref::SelectPart(part.to_string()));
        let select = refs.len() - 1;
        refs.push(Ref::TogglePart(part.to_string()));
        let toggle = refs.len() - 1;
        let chosen = self.part.as_deref() == Some(part);
        let class = format!("ins-row ins-part-row{}", if chosen { " sel" } else { "" });
        let open = self.expanded_parts.contains(part);
        b.node("box").key(part).class(&class).id(&format!("ins-r{select}")).set("role", "treeitem").on_click("rf-inspector:do").style(&format!("padding: 0 8 0 {}", 4 + row.depth * 12)).children(|b| {
            let arrow = b.node("box").key("arrow").class("ins-arrow");
            if row.children > 0 {
                arrow.id(&format!("ins-r{toggle}")).on_click("rf-inspector:do").children(|b| {
                    b.node("svg").set("src", if open { ARROW_OPEN } else { ARROW_CLOSED });
                });
            }
            b.text(&row.tag).key("tag").class("ins-part");
            b.text(&format!("#{}", row.id)).key("id").class("ins-id");
            if !row.snippet.is_empty() {
                b.text(&format!("{:?}", row.snippet)).key("snip").class("ins-snip");
            }
            b.text("part").key("badge").class("ins-part-badge");
        });
    }

    /// A tab for the selected part: its CSS variables (Styles), its
    /// properties (Props), its accessibility node (Access), its place
    /// (Layout, Computed).
    fn part_tab(&self, b: &mut Builder, refs: &mut Vec<Ref>, tab: Tab, j: &Json) {
        let p = &self.part_data;
        let part = text_of(p.get("partId"));
        let head = format!("{}#{}  is a part of a native widget: the widget draws it.", text_of(p.get("kind")), text_of(p.get("id")));
        match tab {
            Tab::Styles => {
                b.text("CSS variables of this part").key("vars-head").class("ins-head");
                let vars = p.get("vars").items();
                if vars.is_empty() {
                    b.text("The widget names no CSS variables for this part.").key("no-vars").class("ins-empty");
                }
                for v in vars {
                    let (name, style) = (text_of(v.get("name")), text_of(v.get("styleId")));
                    b.node("box").key(&name).class("ins-kv").children(|b| {
                        b.text(&format!("{name}:")).key("name").class("ins-prop");
                        self.field(b, refs, Ref::Value { style: style.clone(), name: name.clone(), important: false }, "ins-value", &text_of(v.get("value")), "");
                        b.text(&style).key("place").class("ins-place");
                    });
                }
                b.text("Styles of the widget").key("widget-head").class("ins-head");
                self.styles(b, refs, j);
            }
            Tab::Props => {
                b.text(&head).key("head").class("ins-head");
                if self.editing {
                    b.text("Parts are not markup: they cannot be moved, wrapped or deleted here. Their properties change through the widget.").key("note").class("ins-flash");
                }
                for q in p.get("properties").items() {
                    let name = text_of(q.get("name"));
                    let value = text_of(q.get("value"));
                    b.node("box").key(&name).class("ins-kv").children(|b| {
                        b.text(&name).key("name").class("ins-key");
                        if q.get("editable").as_bool() == Some(true) {
                            let hint = match q.get("choices").items() {
                                [] => text_of(q.get("type")),
                                list => list.iter().map(text_of).collect::<Vec<_>>().join(" | "),
                            };
                            self.field(b, refs, Ref::RegionProp { part: part.clone(), name: name.clone() }, "ins-value", &value, &hint);
                        } else {
                            b.text(&value).key("value").class("ins-val");
                        }
                    });
                }
                let states = p.get("states").items().iter().map(text_of).collect::<Vec<_>>().join(", ");
                if !states.is_empty() {
                    key_values(b, std::iter::once(("states".to_string(), states, false)));
                }
            }
            Tab::Access => {
                let ax = p.get("axId").as_str();
                match j.get("nodes").items().iter().find(|a| ax.is_some() && a.get("nodeId").as_str() == ax) {
                    Some(a) => access(b, &Json::obj([("nodes", Json::arr([a.clone()]))])),
                    None => {
                        b.text("The widget gives screen readers no node for this part.").key("none").class("ins-empty");
                    }
                }
            }
            _ => {
                let r: Vec<String> = p.get("bounds").items().iter().map(|v| num(v.as_f64().unwrap_or(0.0))).collect();
                b.text(&head).key("head").class("ins-head");
                let mut rows = vec![("bounds".to_string(), r.join(" "), false)];
                rows.extend(p.get("vars").items().iter().map(|v| (text_of(v.get("name")), text_of(v.get("value")), false)));
                key_values(b, rows.into_iter());
            }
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
            // a `<style>` of markup loaded without a file: its sheet's
            // name holds an internal node id, which tells a person nothing
            (None, Some(l), Some(s)) if s.starts_with("markup:") => format!("markup:{l}"),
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
        for p in j.get("properties").items().iter().filter(|p| !STYLE_CATEGORIES.contains(&p.get("category").as_str().unwrap_or(""))) {
            let name = text_of(p.get("name"));
            let set = p.get("isSet").as_bool() == Some(true);
            // a text of a language key: the field holds the language's text
            let value = shown_value(p);
            b.node("box").key(&name).class("ins-kv").children(|b| {
                b.text(&name).key("name").class(if set { "ins-key set" } else { "ins-key" });
                self.field(b, refs, Ref::Prop { node, name: name.clone() }, if p.get("keyed").is_null() { "ins-value" } else { "ins-value keyed" }, &value, &text_of(p.get("kind")));
            });
            self.keyed_rows(b, refs, node, p, &name, Ref::Prop { node, name: name.clone() });
        }
    }
}

/// What the field of a property shows: for a text of a language key,
/// the language's text (its template, with the `{placeholders}`); else
/// the property's value.
fn shown_value(p: &Json) -> String {
    match p.get("keyed").get("template").as_str() {
        Some(t) => t.to_string(),
        None => text_of(p.get("value")),
    }
}

impl View {
    /// Under a text property that comes from a language key: which key
    /// and language the field edits, "edit only this node", the
    /// placeholders of the text, and a warning when the text being typed
    /// drops a placeholder that the node passes.
    fn keyed_rows(&self, b: &mut Builder, refs: &mut Vec<Ref>, node: u64, p: &Json, name: &str, field: Ref) {
        let k = p.get("keyed");
        if k.is_null() {
            return;
        }
        let (key, code) = (text_of(k.get("key")), text_of(k.get("language")));
        let file = match (k.get("file").as_str(), k.get("writable").as_bool() == Some(true)) {
            (Some(f), true) => format!(": {f}"),
            (Some(f), false) => format!(": {f}, which cannot be written"),
            (None, _) => ": given in code, Changes can export it".to_string(),
        };
        let what = if k.get("template").is_null() { format!("adds translation `{key}` ({code}){file}") } else { format!("editing translation `{key}` ({code}){file}") };
        b.node("box").key(format!("{name}-keyed")).class("ins-keyed").children(|b| {
            b.text(&what).key("what").class("ins-keyed-text");
            button(b, refs, "own", Ref::OwnText { node, name: name.to_string() }, "edit only this node", "ins-btn ins-only-node");
        });
        let text = self.field_text(&field, &shown_value(p)).to_string();
        if text.contains('{') {
            b.node("box").key(format!("{name}-tpl")).class("ins-tpl").children(|b| {
                for (i, (piece, param)) in template_pieces(&text).into_iter().enumerate() {
                    b.text(piece).key(i).class(if param { "ins-param" } else { "ins-tpl-text" });
                }
            });
        }
        let shown = renderfi::placeholders(&text);
        let lost: Vec<String> = k.get("args").items().iter().filter_map(Json::as_str).filter(|a| !shown.contains(a)).map(|a| format!("{{{a}}}")).collect();
        if !lost.is_empty() {
            b.text(&format!("the text drops {}, which the markup passes (text-args)", lost.join(", "))).key(format!("{name}-lost")).class("ins-warn");
        }
    }

    /// The Lang tab: the language on show (a list to pick another), the
    /// key on top in every language side by side, and every key with a
    /// search, the keys of the selected subtree, and the languages that
    /// miss a key.
    fn translations(&self, b: &mut Builder, refs: &mut Vec<Ref>, j: &Json) {
        let active = self.langs.get("active").as_str().unwrap_or("");
        let languages = self.langs.get("languages").items();
        if languages.is_empty() {
            b.text("The app has no language tables. Load one with Ui::load_language_file: then its texts can be edited here.").key("none").class("ins-empty");
            return;
        }
        // the language on show: a button that opens the list
        b.node("box").key("which").class("ins-actions").children(|b| {
            b.text("Language").class("ins-label");
            let title = if active.is_empty() { "none (own texts) \u{25BE}".to_string() } else { format!("{active} \u{25BE}") };
            button(b, refs, "menu", Ref::LangMenu, &title, if self.lang_open { "ins-btn ins-lang on" } else { "ins-btn ins-lang" });
        });
        if self.lang_open {
            b.node("box").key("menu").class("ins-menu").set("role", "listbox").children(|b| {
                for l in languages.iter().map(|l| (text_of(l.get("code")), l)).chain([(String::new(), &Json::Null)]) {
                    let (code, info) = l;
                    let file = match (info.get("file").as_str(), info.is_null()) {
                        (_, true) => "every node shows its own text".to_string(),
                        (Some(f), _) => format!("{f}  {} keys", text_of(info.get("keys"))),
                        (None, _) => format!("from code  {} keys", text_of(info.get("keys"))),
                    };
                    let on = code == active;
                    refs.push(Ref::UseLang(code.clone()));
                    b.node("box").key(format!("use-{code}")).class(if on { "ins-option on" } else { "ins-option" }).id(&format!("ins-r{}", refs.len() - 1)).set("role", "option").set("selected", on).on_click("rf-inspector:do").children(|b| {
                        b.text(if code.is_empty() { "none" } else { &code }).key("code").class("ins-option-code");
                        b.text(&file).key("file").class("ins-option-file");
                    });
                }
            });
        }
        // the key on top, in every language
        if let Some(key) = &self.lang_key {
            b.text(&format!("`{key}`  used by {} node{}", self.lang_users, if self.lang_users == 1 { "" } else { "s" })).key("key-head").class("ins-head");
            for l in languages {
                let code = text_of(l.get("code"));
                let value = self.lang_row.get("values").get(&code).as_str();
                let class = if value.is_none() { "ins-kv missing" } else { "ins-kv" };
                b.node("box").key(format!("tr-{code}")).class(class).children(|b| {
                    b.text(&code).key("code").class(if code == active { "ins-key set" } else { "ins-key" });
                    let field = Ref::Trans { code: code.clone(), key: key.clone() };
                    self.field(b, refs, field, "ins-value", value.unwrap_or(""), "missing: type the text and press Enter");
                });
                if l.get("file").is_null() {
                    b.text(&format!("{code} was given in code: its changes cannot be saved to a file (Changes can export it)")).key(format!("code-{code}")).class("ins-note");
                }
            }
        }
        // every key
        b.text("Keys").key("keys-head").class("ins-head");
        b.node("box").key("filter").class("ins-line").children(|b| {
            self.field(b, refs, Ref::LangSearch, "ins-field", &self.lang_search, "search keys and texts");
            button(b, refs, "subtree", Ref::LangSubtree, "selected subtree", if self.lang_subtree { "ins-btn on" } else { "ins-btn" });
        });
        let keys = j.get("keys").items();
        if keys.is_empty() {
            b.text(if self.lang_subtree { "The selected node and the nodes inside it use no language key." } else { "No key fits the search." }).key("no-keys").class("ins-empty");
        }
        for row in keys.iter().take(MAX_KEYS) {
            let key = text_of(row.get("key"));
            let missing: Vec<String> = row.get("missing").items().iter().map(text_of).collect();
            let shown = row.get("values").get(active).as_str().or_else(|| row.get("values").pairs().first().and_then(|(_, v)| v.as_str())).unwrap_or("");
            let mut class = String::from("ins-lkey");
            if !missing.is_empty() {
                class.push_str(" missing");
            }
            if self.lang_key.as_deref() == Some(key.as_str()) {
                class.push_str(" on");
            }
            refs.push(Ref::LangKey(key.clone()));
            b.node("box").key(format!("k-{key}")).class(&class).id(&format!("ins-r{}", refs.len() - 1)).set("role", "button").on_click("rf-inspector:do").children(|b| {
                b.text(&key).key("key").class("ins-lkey-name");
                b.text(shown).key("text").class("ins-lkey-text");
                if !missing.is_empty() {
                    b.text(&format!("missing: {}", missing.join(", "))).key("missing").class("ins-lkey-missing");
                }
            });
        }
        if keys.len() > MAX_KEYS {
            b.text(&format!("... {} more: search to find them", keys.len() - MAX_KEYS)).key("more").class("ins-more");
        }
    }
}

/// A button that does `target` when it is clicked.
fn button(b: &mut Builder, refs: &mut Vec<Ref>, key: &str, target: Ref, title: &str, class: &str) {
    refs.push(target);
    b.node("box").key(key).class(class).id(&format!("ins-r{}", refs.len() - 1)).set("role", "button").set("label", title).on_click("rf-inspector:do").children(|b| {
        b.text(title);
    });
}

impl View {
    /// The Props tab while the layout editor is on: what can be done with
    /// the element, its classes, and a typed field for every attribute.
    /// Every change goes to the element's markup.
    fn edit_props(&self, b: &mut Builder, refs: &mut Vec<Ref>, j: &Json) {
        let node = j.get("nodeId").as_u64().unwrap_or(0);
        let source = &self.source;
        if source.get("editable").as_bool() != Some(true) {
            b.text(&format!("<{}> was made in code, not from markup: it has no source to change. Select the element around it.", text_of(j.get("type")))).key("code").class("ins-empty");
            return;
        }
        let file = text_of(source.get("file"));
        let place = if source.get("writable").as_bool() == Some(true) { file.clone() } else { format!("{file}: it cannot be saved there (a bundle, or text in code); Changes can export it") };
        b.text(&format!("<{}>  {place}", text_of(j.get("type")))).key("head").class("ins-head");
        b.node("box").key("ops").class("ins-actions").children(|b| {
            for (op, title) in [("delete", "Delete"), ("duplicate", "Duplicate"), ("unwrap", "Unwrap")] {
                button(b, refs, op, Ref::Op(op), title, "ins-btn");
            }
        });
        b.node("box").key("wrap").class("ins-actions").children(|b| {
            b.text("Wrap in").class("ins-label");
            for (op, title) in [("wrap-row", "Row"), ("wrap-column", "Column"), ("wrap-grid", "Grid")] {
                button(b, refs, op, Ref::Op(op), title, "ins-btn");
            }
        });
        // the classes: one chip each, a field to add one
        let attrs: Vec<(String, String)> = source.get("attributes").items().chunks(2).map(|c| (text_of(&c[0]), c.get(1).map(text_of).unwrap_or_default())).collect();
        let value_of = |name: &str| attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
        let classes: Vec<&str> = value_of("class").unwrap_or("").split_whitespace().collect();
        b.text("Classes").key("classes-head").class("ins-head");
        b.node("box").key("classes").class("ins-chips").children(|b| {
            for class in &classes {
                let rest = classes.iter().filter(|c| *c != class).copied().collect::<Vec<_>>().join(" ");
                b.node("box").key(class).class("ins-chip").children(|b| {
                    b.text(&format!(".{class}"));
                    button(b, refs, "x", Ref::Classes { node, classes: rest }, "×", "ins-x");
                });
            }
            self.field(b, refs, Ref::ClassAdd { node, classes: classes.join(" ") }, "ins-field", "", "add a class");
        });
        if value_of("style").is_some() {
            b.node("box").key("extract").class("ins-line").children(|b| self.field(b, refs, Ref::Extract { node }, "ins-field", "", "extract the style attribute to a class: its name"));
        }
        b.node("box").key("component").class("ins-line").children(|b| self.field(b, refs, Ref::Component { node }, "ins-field", "", "save as a component: its name (then attributes to keep)"));
        // the attributes, each with a field of its kind
        b.text("Attributes").key("attrs-head").class("ins-head");
        for p in j.get("properties").items().iter().filter(|p| !STYLE_CATEGORIES.contains(&p.get("category").as_str().unwrap_or(""))) {
            let name = text_of(p.get("name"));
            if matches!(name.as_str(), "class" | "style") || p.get("flags").items().iter().any(|f| f.as_str() == Some("readOnly")) {
                continue;
            }
            let set = p.get("isSet").as_bool() == Some(true);
            let value = shown_value(p);
            let kind = text_of(p.get("kind"));
            let attr = |value: Option<String>| Ref::AttrSet { node, name: name.clone(), value };
            b.node("box").key(&name).class("ins-kv").children(|b| {
                b.text(&name).key("name").class(if set { "ins-key set" } else { "ins-key" });
                let words = p.get("values").items();
                match kind.as_str() {
                    "bool" => {
                        let on = value == "true";
                        refs.push(attr(Some((!on).to_string())));
                        b.node("box").key("check").class(if on { "ins-check on" } else { "ins-check" }).id(&format!("ins-r{}", refs.len() - 1)).set("role", "checkbox").set("checked", on).set("label", name.as_str()).on_click("rf-inspector:do");
                        b.node("box").key("room").class("ins-grow");
                    }
                    "enum" if words.len() <= 5 => {
                        b.node("box").key("words").class("ins-seg").children(|b| {
                            for w in words.iter().map(text_of) {
                                button(b, refs, &w, attr(Some(w.clone())), &w, if w == value { "ins-word on" } else { "ins-word" });
                            }
                        });
                    }
                    "int" | "float" => {
                        let number: Option<f64> = value.parse().ok();
                        let step = |by: f64| attr(number.map(|n| format!("{}", n + by)));
                        button(b, refs, "less", step(-1.0), "−", "ins-step");
                        self.field(b, refs, Ref::Attr { node, name: name.clone() }, "ins-value", &value, &kind);
                        button(b, refs, "more", step(1.0), "+", "ins-step");
                    }
                    "color" => {
                        b.node("box").key("swatch").class("ins-swatch").style(&format!("background-color: {}", if value.is_empty() { "transparent" } else { &value }));
                        self.field(b, refs, Ref::Attr { node, name: name.clone() }, "ins-value", &value, "color");
                    }
                    _ => {
                        let hint = if words.is_empty() { kind.clone() } else { words.iter().map(text_of).collect::<Vec<_>>().join(" | ") };
                        self.field(b, refs, Ref::Attr { node, name: name.clone() }, "ins-value", &value, &hint);
                    }
                }
                if set {
                    button(b, refs, "reset", attr(None), "×", "ins-x");
                }
            });
            self.keyed_rows(b, refs, node, p, &name, Ref::Attr { node, name: name.clone() });
        }
    }

    /// The Palette tab: what can be put into the app, from the type
    /// registry. A click arms an entry: the next click in the app places
    /// it. Or drag it into the app.
    fn palette(&self, b: &mut Builder, refs: &mut Vec<Ref>, j: &Json) {
        let inserting = self.state.get("inserting").as_str();
        b.text(if inserting.is_some() { "Click in the app where it goes: before or after an element, or into a container. Escape ends it." } else { "Click an entry, then click in the app. Or drag it into the app." }).key("how").class("ins-head");
        b.node("box").key("filter").class("ins-line").children(|b| self.field(b, refs, Ref::PaletteFilter, "ins-field", &self.filter, "filter by name"));
        let filter = self.filter.trim().to_lowercase();
        let mut group = String::new();
        for e in j.get("entries").items() {
            let (name, markup) = (text_of(e.get("name")), text_of(e.get("markup")));
            if !filter.is_empty() && !name.contains(&filter) {
                continue;
            }
            if text_of(e.get("group")) != group {
                group = text_of(e.get("group"));
                b.text(&group).key(format!("group-{group}")).class("ins-head");
            }
            let class = if inserting == Some(markup.as_str()) { "ins-pal on" } else { "ins-pal" };
            refs.push(Ref::Palette(markup));
            b.node("box").key(&name).class(class).id(&format!("ins-r{}", refs.len() - 1)).set("role", "button").set("label", format!("insert {name}")).set("on-drag", "rf-inspector:do").on_click("rf-inspector:do").children(|b| {
                b.text(&name).key("name").class("ins-pal-name");
                b.text(&text_of(e.get("doc"))).key("doc").class("ins-pal-doc");
            });
        }
    }
}

/// The Changes tab while the layout editor is on: Save, Revert, Undo and
/// Redo, and the diff of every file that would be written.
fn edit_changes(view: &View, b: &mut Builder, refs: &mut Vec<Ref>, j: &Json, state: &Json) {
    b.node("box").key("history").class("ins-actions").children(|b| {
        button(b, refs, "save", Ref::Op("save"), "Save all", "ins-btn");
        button(b, refs, "revert", Ref::Op("revert"), "Revert", "ins-btn");
        let step = |b: &mut Builder, refs: &mut Vec<Ref>, op: &'static str, word: &str| {
            let label = state.get(op).as_str();
            button(b, refs, op, Ref::Op(op), &label.map_or(word.to_string(), |l| format!("{word}: {l}")), if label.is_some() { "ins-btn" } else { "ins-btn off" });
        };
        step(b, refs, "undo", "Undo");
        step(b, refs, "redo", "Redo");
    });
    for (k, note) in j.get("notes").items().iter().chain(state.get("notes").items()).enumerate() {
        b.text(&text_of(note)).key(format!("note{k}")).class("ins-flash");
    }
    let files = j.get("files").items();
    if files.is_empty() {
        b.text("No unsaved changes. Move, add or change an element: the change is listed here as a diff of its file.").key("none").class("ins-empty");
    }
    for f in files {
        let file = text_of(f.get("file"));
        let writable = f.get("writable").as_bool() == Some(true);
        let place = match (writable, f.get("new").as_bool() == Some(true)) {
            (true, true) => format!("{file}  (a new file)"),
            (true, false) => file.clone(),
            (false, _) => format!("{file}  cannot be saved where it came from (a bundle, a URL, or text in code)"),
        };
        b.text(&place).key(format!("file-{file}")).class("ins-head");
        if !writable {
            b.node("box").key(format!("export-{file}")).class("ins-line").children(|b| view.field(b, refs, Ref::Export { file: file.clone() }, "ins-field", "", "export as a file: type a path and press Enter"));
        }
        for (i, line) in text_of(f.get("diff")).lines().enumerate().skip(2) {
            let class = match line.chars().next() {
                Some('+') => "ins-diff add",
                Some('-') => "ins-diff del",
                Some('@') => "ins-diff note",
                _ => "ins-diff",
            };
            b.text(line).key(format!("{file}-{i}")).class(class);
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

