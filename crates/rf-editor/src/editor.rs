//! The editor: every operation changes the running UI and the text of the
//! markup file together, as one undo step.
//!
//! **The text is kept beside the tree.** For each markup file that was
//! touched the editor holds the text as it is now ([`Src`]). An operation
//! makes text edits (source.rs), parses the new text, and checks that the
//! new parse has the nodes it expects. Only then it changes the live
//! nodes. The tree is never built again from the file, so the app keeps
//! its node ids and its state.
//!
//! **Which node is which element.** The engine knows where each node came
//! from in the text that was loaded ([`Ui::node_source`]). After the first
//! edit those byte offsets are old. So for each parse the engine made (a
//! generation) the editor keeps a table from that parse's node indices to
//! the indices in the text of now, and brings the tables up to date with
//! every edit. Nodes that the editor made itself are in a table of their
//! own.
//!
//! **Translations**: a text that comes from a language key is changed in
//! the language, not in the markup ([`Editor::set_translation`]). The
//! language file is one more file of the change set: its diff, its save,
//! its undo steps (lang.rs keeps the rest of the file as it is).
//!
//! **CSS** rule edits stay the engine's live edits (`Ui::edit_style`)
//! until [`Editor::save`]: then they are written into the files
//! (css.rs). A node's own style is an attribute of markup and is written
//! at once like every other attribute.

use crate::css::{self, DeclChange, RuleChange};
use crate::source::{Place, Src, TextEdit, apply, indent};
use renderfi::{EditChange, NodeId, StyleEdit, StyleTarget, TOOL_SHEET, Ui, Value};
use rf_app_kit::undo::{Command, Context, UndoStack};
use rf_markup::{AttrValue, NodeKind};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;

type Res<T> = Result<T, String>;

/// The text of a file at one moment, with the tables that say which node
/// is which element of it.
#[derive(Clone, Default, PartialEq)]
struct Snap {
    text: String,
    /// `maps[0]`: from the node indices of the saved text to the indices
    /// in `text`. `maps[g]`, g > 0: the same from generation g.
    maps: Vec<Vec<Option<u32>>>,
    /// The nodes the editor made or moved here: node, index in `text`.
    own: Vec<(NodeId, u32)>,
    /// The save `maps[0]` counts from.
    base: u32,
}

/// One markup file the editor changes.
struct File {
    /// The asset path, or `inline:<n>` for markup given as text in code.
    key: String,
    asset: Option<String>,
    /// The text as it is on disk (or was given).
    saved: String,
    src: Src,
    snap: Arc<Snap>,
    /// Per generation (from 1): where a node's span starts -> its index.
    starts: Vec<HashMap<u32, u32>>,
    /// How often the file was saved.
    saves: u32,
}

fn starts_of(src: &Src) -> HashMap<u32, u32> {
    (0..src.doc.nodes.len()).filter(|&i| !src.range(i).is_empty()).map(|i| (src.range(i).start as u32, i as u32)).collect()
}

fn identity(n: usize) -> Vec<Option<u32>> {
    (0..n as u32).map(Some).collect()
}

/// The language file of one language the editor changed.
struct LangFile {
    code: String,
    /// The asset path, or `lang:<code>` for a language the app gave in code.
    key: String,
    asset: Option<String>,
    /// The text as it is on disk (for a language from code: its table as text).
    saved: String,
    text: String,
}

/// A style edit as it was when a save wrote it: target, property, value
/// and whether it is switched off.
type SavedEdit = (StyleTarget, String, Option<(String, bool)>, bool);

/// What the commands change besides the UI.
#[derive(Default)]
pub struct State {
    files: Vec<File>,
    langs: Vec<LangFile>,
    /// (the engine's parse, file) -> generation.
    docs: HashMap<(u64, usize), usize>,
    own: HashMap<NodeId, (usize, u32)>,
    selection: Vec<NodeId>,
    /// Nodes that steps took out of the tree: destroyed when no step
    /// holds them any more.
    held: Vec<(Weak<()>, NodeId)>,
    /// Style edits that are in a saved markup file already.
    saved_style: Vec<SavedEdit>,
    notes: Vec<String>,
    version: u64,
    /// A file changed on disk: the undo steps are of no use any more.
    stale: bool,
}

impl State {
    fn install(&mut self, f: usize, snap: Arc<Snap>) {
        let file = &mut self.files[f];
        if file.snap.text != snap.text {
            file.src = Src::parse(snap.text.clone()).unwrap_or_else(|_| Src::parse(String::new()).expect("empty markup parses"));
        }
        self.own.retain(|_, (of, _)| *of != f);
        self.own.extend(snap.own.iter().map(|&(n, i)| (n, (f, i))));
        file.snap = snap;
        self.version += 1;
    }

    /// Destroy the nodes that no undo step can bring back.
    fn sweep(&mut self, ui: &mut Ui) {
        self.held.retain(|(keep, node)| {
            if keep.strong_count() > 0 {
                return true;
            }
            if ui.context().node(*node).is_some_and(|n| n.parent.is_none()) && ui.context().root() != Some(*node) {
                let _ = ui.destroy(*node);
            }
            false
        });
    }
}

/// A place in the live tree: the parent and the child that comes next.
type Slot = Option<(NodeId, Option<NodeId>)>;

/// The children of `parent` as markup has them: the light children of a
/// component instance, else the node's children.
fn child_list(ui: &Ui, parent: NodeId) -> Vec<NodeId> {
    if ui.context().type_info(parent).is_some_and(|t| t.component) {
        return ui.component_children(parent);
    }
    ui.context().node(parent).map(|n| n.children.clone()).unwrap_or_default()
}

fn put(ui: &mut Ui, node: NodeId, slot: &Slot) {
    let _ = ui.context_mut().detach(node);
    if let Some((parent, before)) = slot {
        let list = child_list(ui, *parent);
        let index = before.and_then(|b| list.iter().position(|&c| c == b)).unwrap_or(usize::MAX);
        let _ = ui.insert_child(*parent, index, node);
    }
}

fn set_raw(ui: &mut Ui, node: NodeId, name: &str, value: &Option<Value>) {
    let _ = ui.set(node, name, value.clone().unwrap_or(Value::Null));
}

/// Make the live style edits equal to `want`.
fn restore_styles(ui: &mut Ui, want: &[StyleEdit]) {
    let same = |a: &StyleEdit, b: &StyleEdit| a.target == b.target && a.name == b.name;
    for e in ui.style_edits().to_vec() {
        if !want.iter().any(|w| same(w, &e)) {
            ui.revert_style_edit(e.id);
        }
    }
    for w in want {
        let now = ui.style_edits().iter().find(|e| same(e, w)).map(|e| (e.value.clone(), e.disabled));
        if now == Some((w.value.clone(), w.disabled)) {
            continue;
        }
        if let Some((value, important)) = &w.value {
            let _ = ui.edit_style(&w.target, &w.name, EditChange::Set { value: value.clone(), important: *important });
        }
        let _ = ui.edit_style(&w.target, &w.name, if w.disabled { EditChange::Disable } else { EditChange::Enable });
    }
}

/// One change of the live UI that can be taken back.
enum Live {
    Prop { node: NodeId, name: String, before: Option<Value>, after: Option<Value> },
    Place { node: NodeId, from: Slot, to: Slot, _keep: Rc<()> },
    Styles { before: Vec<StyleEdit>, after: Vec<StyleEdit> },
    /// The text of a language key (`None`: the language had no such key).
    Lang { code: String, key: String, before: Option<String>, after: Option<String> },
}

impl Live {
    fn apply(&self, ui: &mut Ui) {
        match self {
            Live::Prop { node, name, after, .. } => set_raw(ui, *node, name, after),
            Live::Place { node, to, .. } => put(ui, *node, to),
            Live::Styles { after, .. } => restore_styles(ui, after),
            Live::Lang { code, key, after, .. } => drop(ui.set_translation(code, key, after.as_deref())),
        }
    }

    fn revert(&self, ui: &mut Ui) {
        match self {
            Live::Prop { node, name, before, .. } => set_raw(ui, *node, name, before),
            Live::Place { node, from, .. } => put(ui, *node, from),
            Live::Styles { before, .. } => restore_styles(ui, before),
            Live::Lang { code, key, before, .. } => drop(ui.set_translation(code, key, before.as_deref())),
        }
    }
}

/// What the undo stack's commands get: the UI and the editor's tables.
pub struct Cx<'a> {
    ui: &'a mut Ui,
    st: &'a mut State,
}

struct EditCx;

impl Context for EditCx {
    type Of<'a> = Cx<'a>;
}

/// One undo step: the files before and after, and the live changes.
struct Step {
    label: String,
    files: Vec<(usize, Arc<Snap>, Arc<Snap>)>,
    /// Language files: index, the text before and after.
    langs: Vec<(usize, Arc<str>, Arc<str>)>,
    live: Vec<Live>,
    /// The selection before and after.
    sel: Option<(Vec<NodeId>, Vec<NodeId>)>,
    /// Steps with the same key that come quickly one after the other are
    /// one step (typing a value, dragging a handle).
    key: Option<u64>,
}

impl Command<EditCx> for Step {
    fn apply(&mut self, cx: &mut Cx<'_>) {
        for (f, _, after) in &self.files {
            cx.st.install(*f, after.clone());
        }
        for (f, _, after) in &self.langs {
            cx.st.langs[*f].text = after.to_string();
            cx.st.version += 1;
        }
        for l in &self.live {
            l.apply(cx.ui);
        }
        if let Some((_, after)) = &self.sel {
            cx.st.selection = after.clone();
        }
    }

    fn revert(&mut self, cx: &mut Cx<'_>) {
        for l in self.live.iter().rev() {
            l.revert(cx.ui);
        }
        for (f, before, _) in self.files.iter().rev() {
            cx.st.install(*f, before.clone());
        }
        for (f, before, _) in self.langs.iter().rev() {
            cx.st.langs[*f].text = before.to_string();
            cx.st.version += 1;
        }
        if let Some((before, _)) = &self.sel {
            cx.st.selection = before.clone();
        }
    }

    fn label(&self) -> &str {
        &self.label
    }

    fn merge_key(&self) -> Option<u64> {
        self.key
    }

    fn merge(&mut self, next: &dyn std::any::Any) -> bool {
        let Some(next) = next.downcast_ref::<Step>() else { return false };
        if next.key != self.key || next.live.len() != 1 || self.live.len() != 1 {
            return false;
        }
        match (&mut self.live[0], &next.live[0]) {
            (Live::Prop { after, .. }, Live::Prop { after: new, .. }) => *after = new.clone(),
            (Live::Styles { after, .. }, Live::Styles { after: new, .. }) => *after = new.clone(),
            (Live::Lang { after, .. }, Live::Lang { after: new, .. }) => *after = new.clone(),
            _ => return false,
        }
        for (f, before, after) in &next.langs {
            match self.langs.iter_mut().find(|(of, ..)| of == f) {
                Some(mine) => mine.2 = after.clone(),
                None => self.langs.push((*f, before.clone(), after.clone())),
            }
        }
        for (f, before, after) in &next.files {
            match self.files.iter_mut().find(|(of, ..)| of == f) {
                Some(mine) => mine.2 = after.clone(),
                None => self.files.push((*f, before.clone(), after.clone())),
            }
        }
        true
    }

    fn size(&self) -> usize {
        std::mem::size_of::<Self>() + self.files.iter().map(|(_, _, after)| after.text.len() + after.maps.iter().map(|m| m.len() * 8).sum::<usize>()).sum::<usize>() + self.langs.iter().map(|(_, a, b)| a.len() + b.len()).sum::<usize>()
    }
}

fn key_of(node: NodeId, name: &str) -> Option<u64> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (node.0, name).hash(&mut h);
    Some(h.finish())
}

/// A text edit that was planned and checked, not yet in the file.
struct Change {
    file: usize,
    snap: Snap,
    /// The new index of each place of the node list given to `change`.
    order: Vec<usize>,
}

/// The diff of one file ([`Editor::diff`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FileDiff {
    /// The asset path (or `inline:<n>` for markup given in code).
    pub file: String,
    /// Where [`Editor::save`] writes it. `None`: it cannot be written (a
    /// bundle, a URL, text in code): use [`Editor::export`].
    pub path: Option<PathBuf>,
    /// The file is not on disk yet.
    pub new: bool,
    /// The change in the unified diff form.
    pub diff: String,
}

/// What [`Editor::save`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SaveReport {
    /// The files written, as asset paths.
    pub saved: Vec<String>,
    /// The files that have changes and could not be written, with the reason.
    pub skipped: Vec<(String, String)>,
}

/// What a tool shows about the editor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub selection: Vec<NodeId>,
    pub undo: Option<String>,
    pub redo: Option<String>,
    /// There are changes that are not saved.
    pub dirty: bool,
    /// Things the user should know (a file changed on disk...).
    pub notes: Vec<String>,
}

/// Style edits put into file texts ([`Editor::bake`]).
#[derive(Default)]
struct Baked {
    /// file -> (the text before, the text after, it is a markup file).
    files: Vec<(String, String, String, bool)>,
    /// The edits that went into each file, by index into `files`.
    edits: Vec<(usize, StyleTarget, String)>,
    /// Edits that have no file to go to, as messages.
    unwritten: Vec<String>,
}

/// The layout editor of one `Ui`. See the module text.
#[derive(Default)]
pub struct Editor {
    st: State,
    undo: UndoStack<EditCx>,
    /// The number of undo steps when the files were last saved.
    saved_at: usize,
    /// The file new CSS rules go to (`None`: the editor picks one).
    pub rule_file: Option<String>,
}

fn parent_of(ui: &Ui, node: NodeId) -> Option<NodeId> {
    ui.context().node(node).and_then(|n| n.parent)
}

/// The names and values of `style="..."` text.
fn decls_of(style: &str) -> Vec<(String, String)> {
    style.split(';').filter_map(|d| d.split_once(':')).map(|(n, v)| (n.trim().to_string(), v.trim().to_string())).filter(|(n, _)| !n.is_empty()).collect()
}

/// The start and end tag of the container that [`Editor::wrap`] makes:
/// `row`, `column`, `grid`, or the name of an element type.
fn container_tags(kind: &str) -> (String, String) {
    match kind {
        "row" => ("<box style=\"flex-direction: row\">".into(), "</box>".into()),
        "column" => ("<box style=\"flex-direction: column\">".into(), "</box>".into()),
        "grid" => ("<box style=\"display: grid; grid-template-columns: 1fr 1fr\">".into(), "</box>".into()),
        tag => (format!("<{tag}>"), format!("</{tag}>")),
    }
}

impl Editor {
    pub fn new() -> Editor {
        Editor::default()
    }

    /// Grows with every change the editor makes (tools compare it).
    pub fn version(&self) -> u64 {
        self.st.version + self.undo.version()
    }

    // ---- which node is which element -------------------------------------------------

    fn file_for(&mut self, ui: &Ui, node: NodeId, source: &renderfi::NodeSource) -> Option<usize> {
        let key = source.file.clone().unwrap_or_else(|| format!("inline:{}", source.doc));
        if let Some(f) = self.st.files.iter().position(|f| f.key == key) {
            return Some(f);
        }
        let text = match &source.file {
            Some(file) => String::from_utf8(ui.read_asset(file)?).ok()?,
            // text in code: only the markup the app's root came from (not
            // the insides that widgets build from text of their own)
            None => {
                let root = ui.context().root().and_then(|r| ui.node_source(r))?;
                ui.markup_text(node).filter(|_| root.doc == source.doc)?.to_string()
            }
        };
        let src = Src::parse(text.clone()).ok()?;
        let n = src.doc.nodes.len();
        let snap = Arc::new(Snap { text: text.clone(), maps: vec![identity(n)], own: Vec::new(), base: 0 });
        self.st.files.push(File { key, asset: source.file.clone(), saved: text, src, snap, starts: Vec::new(), saves: 0 });
        Some(self.st.files.len() - 1)
    }

    /// The generation of the engine's parse `doc` of file `f`. A parse
    /// not seen before read the file as it is on disk now.
    fn generation(&mut self, ui: &Ui, f: usize, doc: u64) -> Option<usize> {
        if let Some(&g) = self.st.docs.get(&(doc, f)) {
            return (g < self.st.files[f].snap.maps.len()).then_some(g);
        }
        let file = &mut self.st.files[f];
        if let Some(disk) = file.asset.as_ref().and_then(|a| ui.read_asset(a)).and_then(|b| String::from_utf8(b).ok())
            && disk != file.saved
        {
            // changed by another program: start again from the disk
            let src = Src::parse(disk.clone()).ok()?;
            let mut maps: Vec<Vec<Option<u32>>> = file.snap.maps.iter().map(|m| vec![None; m.len()]).collect();
            maps[0] = identity(src.doc.nodes.len());
            if file.snap.text != file.saved {
                self.st.notes.push(format!("{} changed on disk: the changes to it that were not saved are gone", file.key));
            }
            file.saves += 1;
            (file.saved, file.src) = (disk.clone(), src);
            file.snap = Arc::new(Snap { text: disk, maps, own: Vec::new(), base: file.saves });
            self.st.own.retain(|_, (of, _)| *of != f);
            self.st.stale = true;
        }
        let file = &mut self.st.files[f];
        if file.snap.base != file.saves {
            return None; // undone to before a save: the tables are of an older text
        }
        // the tables of the saved text are this parse's tables
        let saved = if file.snap.text == file.saved { None } else { Src::parse(file.saved.clone()).ok() };
        file.starts.push(starts_of(saved.as_ref().unwrap_or(&file.src)));
        let mut snap = (*file.snap).clone();
        snap.maps.push(snap.maps[0].clone());
        file.snap = Arc::new(snap);
        let g = file.snap.maps.len() - 1;
        debug_assert_eq!(g, file.starts.len());
        self.st.docs.insert((doc, f), g);
        Some(g)
    }

    /// The element of markup that `node` is: the file and the node's index
    /// in the file's text of now. `None`: the node was made in code, or
    /// source positions are off.
    fn resolve(&mut self, ui: &Ui, node: NodeId) -> Option<(usize, usize)> {
        if let Some(&(f, i)) = self.st.own.get(&node) {
            return Some((f, i as usize));
        }
        let source = ui.node_source(node)?;
        let start = source.span?.node.start;
        let f = self.file_for(ui, node, &source)?;
        let g = self.generation(ui, f, source.doc)?;
        if std::mem::take(&mut self.st.stale) {
            self.undo.clear();
            self.saved_at = 0;
        }
        let file = &self.st.files[f];
        let first = *file.starts[g - 1].get(&start)?;
        file.snap.maps[g].get(first as usize).copied().flatten().map(|i| (f, i as usize))
    }

    /// True when `node` came from markup the editor can change.
    pub fn editable(&mut self, ui: &Ui, node: NodeId) -> bool {
        self.resolve(ui, node).is_some()
    }

    /// `node`, or the nearest node above it that came from markup: the
    /// inside of a widget or of a component instance stands for the
    /// element that made it.
    pub fn editable_at(&mut self, ui: &Ui, node: NodeId) -> Option<NodeId> {
        let mut cur = Some(node);
        while let Some(n) = cur {
            if self.editable(ui, n) {
                return Some(n);
            }
            cur = parent_of(ui, n);
        }
        None
    }

    /// The file of `node` (an asset path, or `inline:<n>`).
    pub fn file_of(&mut self, ui: &Ui, node: NodeId) -> Option<String> {
        self.resolve(ui, node).map(|(f, _)| self.st.files[f].key.clone())
    }

    /// The text of `node`'s element as the file has it now.
    pub fn markup_of(&mut self, ui: &Ui, node: NodeId) -> Option<String> {
        let (f, i) = self.resolve(ui, node)?;
        Some(self.st.files[f].src.node_text(i, i))
    }

    /// The attributes of `node`'s element as the file has them now, in
    /// order: name and value (a flag is `true`, a binding `{path}`).
    pub fn attributes_of(&mut self, ui: &Ui, node: NodeId) -> Vec<(String, String)> {
        let Some((f, i)) = self.resolve(ui, node) else { return Vec::new() };
        let src = &self.st.files[f].src;
        match &src.doc.nodes[i].kind {
            NodeKind::Element { attrs, .. } => attrs.iter().filter_map(|a| Some((a.name.clone(), src.attr_value(i, &a.name)?))).collect(),
            NodeKind::Text(_) => Vec::new(),
        }
    }

    fn element(&mut self, ui: &Ui, node: NodeId) -> Res<(usize, usize)> {
        if ui.context().node(node).is_none() {
            return Err(format!("no node with the id {}", node.0));
        }
        self.resolve(ui, node).ok_or_else(|| {
            if ui.source_positions() { format!("{} was not made from markup (or its markup was given as text while the app was not in editor mode): there is no source to change", ui.describe(node)) } else { "source positions are off: run the app in debug or editor mode (RF_MODE=editor)".to_string() }
        })
    }

    /// The live node of the element that is the parent of `node`'s
    /// element in the file.
    fn live_parent(&mut self, ui: &Ui, node: NodeId) -> Option<NodeId> {
        let (f, i) = self.resolve(ui, node)?;
        let want = self.st.files[f].src.doc.nodes[i].parent?;
        let mut cur = parent_of(ui, node);
        while let Some(p) = cur {
            if let Some(at) = self.resolve(ui, p) {
                return (at == (f, want)).then_some(p);
            }
            cur = parent_of(ui, p);
        }
        None
    }

    /// The node of the element that holds `node`'s element in the markup
    /// (for a child of a component instance: the instance).
    pub fn markup_parent(&mut self, ui: &Ui, node: NodeId) -> Option<NodeId> {
        self.live_parent(ui, node)
    }

    /// The children of `parent` that came from markup, in order.
    pub fn markup_children(&mut self, ui: &Ui, parent: NodeId) -> Vec<NodeId> {
        child_list(ui, parent).into_iter().filter(|&c| self.editable(ui, c)).collect()
    }

    fn slot_of(&mut self, ui: &Ui, node: NodeId) -> Slot {
        parent_of(ui, node)?; // (a node that was just built is nowhere yet)
        let parent = self.live_parent(ui, node).or_else(|| parent_of(ui, node))?;
        let list = child_list(ui, parent);
        let next = list.iter().position(|&c| c == node).and_then(|k| list.get(k + 1)).copied();
        Some((parent, next))
    }

    // ---- steps -------------------------------------------------------------------------

    /// Plan text edits of file `f`: the new text must parse and have the
    /// nodes of `seq`, the new node list in document order (`Some(i)`: node
    /// `i` of the text of now, `None`: a new node). Nothing changes yet.
    fn change(&self, f: usize, edits: Vec<TextEdit>, seq: &[Option<usize>]) -> Res<Change> {
        let file = &self.st.files[f];
        let text = apply(&file.snap.text, edits);
        let new = Src::parse(text.clone()).map_err(|e| format!("the change would break the markup of {}: {e}", file.key))?;
        let order = new.order();
        let fits = order.len() == seq.len() && seq.iter().zip(&order).all(|(old, &now)| old.is_none_or(|o| file.src.doc.nodes[o].tag() == new.doc.nodes[now].tag()));
        if !fits {
            return Err(format!("{}: the text around the element does not allow this change (text beside it would run together); change the file by hand", file.key));
        }
        let mut remap: Vec<Option<u32>> = vec![None; file.src.doc.nodes.len()];
        for (old, &now) in seq.iter().zip(&order) {
            if let Some(o) = old {
                remap[*o] = Some(now as u32);
            }
        }
        let through = |i: Option<u32>| i.and_then(|i| remap.get(i as usize).copied().flatten());
        let maps = file.snap.maps.iter().map(|m| m.iter().map(|&i| through(i)).collect()).collect();
        let own = file.snap.own.iter().filter_map(|&(n, i)| Some((n, through(Some(i))?))).collect();
        Ok(Change { file: f, snap: Snap { text, maps, own, base: file.snap.base }, order })
    }

    /// Keep a step whose live changes are done already.
    fn commit(&mut self, ui: &mut Ui, label: &str, changes: Vec<Change>, live: Vec<Live>, select: Option<Vec<NodeId>>, key: Option<u64>) {
        let mut files = Vec::new();
        for c in changes {
            let after = Arc::new(c.snap);
            files.push((c.file, self.st.files[c.file].snap.clone(), after.clone()));
            self.st.install(c.file, after);
        }
        for l in &live {
            if let Live::Place { node, _keep, .. } = l {
                self.st.held.push((Rc::downgrade(_keep), *node));
            }
        }
        let sel = select.map(|after| (std::mem::replace(&mut self.st.selection, after.clone()), after));
        self.st.version += 1;
        self.undo.record(Step { label: label.to_string(), files, langs: Vec::new(), live, sel, key });
        self.st.sweep(ui);
    }

    /// Run `f` as one undo step. When it fails, what it did is taken back.
    fn group<T>(&mut self, ui: &mut Ui, label: &str, f: impl FnOnce(&mut Editor, &mut Ui) -> Res<T>) -> Res<T> {
        self.undo.begin(label);
        let done = f(self, ui);
        match &done {
            Ok(_) => self.undo.commit(),
            Err(_) => self.undo.cancel(&mut Cx { ui, st: &mut self.st }),
        }
        self.st.sweep(ui);
        done
    }

    fn place(&mut self, ui: &mut Ui, node: NodeId, to: Slot) -> Live {
        let from = self.slot_of(ui, node);
        put(ui, node, &to);
        Live::Place { node, from, to, _keep: Rc::new(()) }
    }

    fn prop(ui: &mut Ui, node: NodeId, name: &str, value: Option<&str>) -> Res<Live> {
        let get = |ui: &Ui| ui.context().lookup_atom(name).and_then(|a| ui.context().get_set(node, a).cloned());
        let before = get(ui);
        match value {
            Some(v) if v.starts_with('{') && v.ends_with('}') => return Err(format!("{name}: a data binding cannot be set here; write it in the file")),
            Some(v) => ui.set(node, name, v),
            None => ui.set(node, name, Value::Null),
        }
        .map_err(|e| format!("{name}: {e}"))?;
        Ok(Live::Prop { node, name: name.to_string(), before, after: get(ui) })
    }

    /// Build `markup` (one element) as live nodes, not yet in the tree.
    fn build(ui: &mut Ui, markup: &str) -> Res<NodeId> {
        ui.load_markup(markup).map_err(|d| d.first().map(|d| d.to_string()).unwrap_or_else(|| "the markup does not load".into()))
    }

    /// Note the nodes below `root`, built from the text `block`, as the
    /// elements at `indices` (one per node of `block`, in document order).
    fn adopt(ui: &Ui, root: NodeId, block: &Src, indices: &[usize], snap: &mut Snap) {
        let Some(doc) = ui.node_source(root).map(|s| s.doc) else { return };
        let order = block.order();
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            stack.extend(ui.context().node(n).map(|x| x.children.clone()).unwrap_or_default());
            let at = ui.node_source(n).filter(|s| s.doc == doc).and_then(|s| block.node_at(s.span?.node.start)).and_then(|i| order.iter().position(|&o| o == i));
            if let Some(&index) = at.and_then(|k| indices.get(k)) {
                snap.own.push((n, index as u32));
            }
        }
    }

    // ---- the selection -----------------------------------------------------------------

    pub fn selection(&self) -> &[NodeId] {
        &self.st.selection
    }

    /// Select these nodes (dead ones are left out).
    pub fn select(&mut self, ui: &Ui, nodes: &[NodeId]) {
        let mut list: Vec<NodeId> = Vec::new();
        for &n in nodes {
            if ui.context().node(n).is_some() && !list.contains(&n) {
                list.push(n);
            }
        }
        if list != self.st.selection {
            self.st.selection = list;
            self.st.version += 1;
        }
    }

    /// `nodes` without the ones that are inside another of them.
    fn tops(ui: &Ui, nodes: &[NodeId]) -> Vec<NodeId> {
        let tree = ui.context().tree();
        nodes.iter().copied().filter(|&n| !nodes.iter().any(|&o| o != n && tree.is_ancestor(o, n))).collect()
    }

    // ---- attributes and styles ---------------------------------------------------------

    fn prop_step(&mut self, ui: &mut Ui, node: NodeId, f: usize, edit: Option<TextEdit>, name: &str, value: Option<&str>) -> Res<()> {
        let seq: Vec<Option<usize>> = self.st.files[f].src.order().into_iter().map(Some).collect();
        let change = match edit {
            Some(e) => Some(self.change(f, vec![e], &seq)?),
            None => None,
        };
        let live = Editor::prop(ui, node, name, value)?;
        if change.is_none() && matches!(&live, Live::Prop { before, after, .. } if before == after) {
            return Ok(());
        }
        self.commit(ui, &format!("Set {name}"), change.into_iter().collect(), vec![live], None, key_of(node, name));
        Ok(())
    }

    /// Set an attribute of `node` in the UI and in its markup, or take it
    /// away (`None`). `text` is the text inside the element; `style` is
    /// the whole style attribute.
    pub fn set_attribute(&mut self, ui: &mut Ui, node: NodeId, name: &str, value: Option<&str>) -> Res<()> {
        let (f, i) = self.element(ui, node)?;
        let src = &self.st.files[f].src;
        if name == "style" {
            let (old, new) = (decls_of(&src.attr_value(i, "style").unwrap_or_default()), decls_of(value.unwrap_or("")));
            return self.group(ui, "Set style", |ed, ui| {
                for (prop, _) in old.iter().filter(|(p, _)| !new.iter().any(|(n, _)| n == p)) {
                    ed.set_style(ui, node, prop, None)?;
                }
                new.iter().try_for_each(|(prop, v)| ed.set_style(ui, node, prop, Some(v)))
            });
        }
        let edit = match (&src.doc.nodes[i].kind, name, value) {
            (NodeKind::Text(_), "text", Some(v)) => Some(TextEdit { range: src.range(i), text: crate::source::escape_text(v) }),
            (NodeKind::Text(_), ..) => return Err("loose text has only its text".into()),
            (_, "text", Some(v)) if src.attr_value(i, "text").is_none() => src.set_text(i, v).or_else(|| src.set_attr(i, name, value)),
            _ => src.set_attr(i, name, value),
        };
        self.prop_step(ui, node, f, edit, name, value)
    }

    /// Set one property in the `style` attribute of `node`, or take it
    /// away (`None`).
    pub fn set_style(&mut self, ui: &mut Ui, node: NodeId, prop: &str, value: Option<&str>) -> Res<()> {
        let (f, i) = self.element(ui, node)?;
        if self.st.files[f].src.doc.nodes[i].tag().is_none() {
            return Err("loose text has no style: wrap it in <text>".into());
        }
        let edit = self.st.files[f].src.set_style(i, prop, value);
        self.prop_step(ui, node, f, edit, prop, value)
    }

    /// The newest step takes no more changes of the same value (a drag
    /// ended, a field was left).
    pub fn seal(&mut self) {
        self.undo.seal();
    }

    // ---- the tree ----------------------------------------------------------------------

    /// Where new markup goes: the file, the parent element and the place.
    fn target(&mut self, ui: &Ui, parent: NodeId, before: Option<NodeId>) -> Res<(usize, usize, Place)> {
        let (f, p) = self.element(ui, parent)?;
        if self.st.files[f].src.doc.nodes[p].tag().is_none() {
            return Err("text cannot hold elements".into());
        }
        let Some(b) = before else { return Ok((f, p, Place::Append(p))) };
        match self.resolve(ui, b) {
            Some((bf, bi)) if bf == f && self.st.files[f].src.doc.nodes[bi].parent == Some(p) => Ok((f, p, Place::Before(bi))),
            _ => Err(format!("{} is not a child of {} in the markup", ui.describe(b), ui.describe(parent))),
        }
    }

    /// The node list of file `f` with `count` new nodes at `place`, and
    /// the position where they begin.
    fn seq_with(src: &Src, mut seq: Vec<Option<usize>>, place: Place, block: Vec<Option<usize>>) -> (Vec<Option<usize>>, usize) {
        let at = match place {
            Place::Before(b) => seq.iter().position(|&t| t == Some(b)).unwrap_or(seq.len()),
            Place::Append(p) => {
                let inside = src.subtree(p);
                seq.iter().rposition(|t| t.is_some_and(|i| inside.contains(&i))).map_or(seq.len(), |k| k + 1)
            }
        };
        seq.splice(at..at, block);
        (seq, at)
    }

    /// Add `markup` (one element) as a child of `parent`, before the
    /// child `before` (or as the last). The text gets the indentation of
    /// the elements beside it. Returns the new node.
    pub fn insert(&mut self, ui: &mut Ui, parent: NodeId, before: Option<NodeId>, markup: &str) -> Res<NodeId> {
        self.insert_as(ui, parent, before, markup, "Insert")
    }

    fn insert_as(&mut self, ui: &mut Ui, parent: NodeId, before: Option<NodeId>, markup: &str, label: &str) -> Res<NodeId> {
        let markup = markup.trim();
        let (f, _, place) = self.target(ui, parent, before)?;
        let block = Src::parse(markup.to_string())?;
        if block.doc.roots.len() != 1 || block.doc.nodes[block.doc.roots[0]].tag().is_none() {
            return Err("the markup to insert must be one element".into());
        }
        let src = &self.st.files[f].src;
        let edit = src.insert(place, markup);
        let (seq, at) = Editor::seq_with(src, src.order().into_iter().map(Some).collect(), place, vec![None; block.doc.nodes.len()]);
        let mut change = self.change(f, vec![edit], &seq)?;
        let node = Editor::build(ui, markup)?;
        Editor::adopt(ui, node, &block, &change.order[at..], &mut change.snap);
        let live = self.place(ui, node, Some((parent, before)));
        self.commit(ui, label, vec![change], vec![live], Some(vec![node]), None);
        Ok(node)
    }

    /// Move `nodes` into `parent`, before its child `before` (or to the
    /// end), in the order given. With `copy` they stay and copies go
    /// there. One undo step. Returns the moved nodes, or the copies.
    pub fn move_to(&mut self, ui: &mut Ui, nodes: &[NodeId], parent: NodeId, before: Option<NodeId>, copy: bool) -> Res<Vec<NodeId>> {
        let nodes = Editor::tops(ui, nodes);
        let moved = self.group(ui, if copy { "Duplicate" } else { "Move" }, |ed, ui| nodes.iter().map(|&n| ed.move_one(ui, n, parent, before, copy)).collect::<Res<Vec<NodeId>>>())?;
        self.select(ui, &moved);
        Ok(moved)
    }

    fn move_one(&mut self, ui: &mut Ui, node: NodeId, parent: NodeId, before: Option<NodeId>, copy: bool) -> Res<NodeId> {
        let (sf, si) = self.element(ui, node)?;
        let snippet = self.st.files[sf].src.node_text(si, si);
        if copy {
            return self.insert_as(ui, parent, before, &snippet, "Duplicate");
        }
        if ui.context().tree().is_ancestor(node, parent) {
            return Err(format!("{} cannot go into itself", ui.describe(node)));
        }
        if before == Some(node) {
            return Ok(node);
        }
        let (tf, p, place) = self.target(ui, parent, before)?;
        let src = &self.st.files[sf].src;
        if src.doc.nodes[si].parent.is_none() {
            return Err(format!("{} is the root element of {}: it cannot be moved", ui.describe(node), self.st.files[sf].key));
        }
        if tf == sf {
            // there already?
            let siblings = src.kids(p);
            let next = siblings.iter().position(|&c| c == si).map(|k| siblings.get(k + 1).copied());
            match (place, next) {
                (Place::Before(b), Some(Some(n))) if n == b => return Ok(node),
                (Place::Append(_), Some(None)) => return Ok(node),
                _ => {}
            }
        }
        let block = src.subtree(si);
        let without: Vec<Option<usize>> = src.order().into_iter().filter(|i| !block.contains(i)).map(Some).collect();
        let mut changes = Vec::new();
        if tf == sf {
            let (seq, _) = Editor::seq_with(src, without, place, block.iter().copied().map(Some).collect());
            changes.push(self.change(sf, vec![src.remove(si, si), src.insert(place, &snippet)], &seq)?);
        } else {
            let from = self.change(sf, vec![src.remove(si, si)], &without)?;
            let target = &self.st.files[tf].src;
            let (seq, at) = Editor::seq_with(target, target.order().into_iter().map(Some).collect(), place, vec![None; block.len()]);
            let mut to = self.change(tf, vec![target.insert(place, &snippet)], &seq)?;
            // the moved nodes are elements of the other file now
            let mut stack = vec![node];
            while let Some(n) = stack.pop() {
                stack.extend(ui.context().node(n).map(|x| x.children.clone()).unwrap_or_default());
                if let Some(k) = self.resolve(ui, n).filter(|(f, _)| *f == sf).and_then(|(_, i)| block.iter().position(|&b| b == i)) {
                    to.snap.own.push((n, to.order[at + k] as u32));
                }
            }
            changes.extend([from, to]);
        }
        let live = self.place(ui, node, Some((parent, before)));
        self.commit(ui, "Move", changes, vec![live], None, None);
        Ok(node)
    }

    /// Take `nodes` out of the UI and out of their markup. One undo step.
    pub fn remove(&mut self, ui: &mut Ui, nodes: &[NodeId]) -> Res<()> {
        let nodes = Editor::tops(ui, nodes);
        self.group(ui, "Delete", |ed, ui| {
            for &node in &nodes {
                let (f, i) = ed.element(ui, node)?;
                let src = &ed.st.files[f].src;
                if src.doc.nodes[i].parent.is_none() {
                    return Err(format!("{} is the root element of {}: it cannot be deleted", ui.describe(node), ed.st.files[f].key));
                }
                let block = src.subtree(i);
                let seq: Vec<Option<usize>> = src.order().into_iter().filter(|n| !block.contains(n)).map(Some).collect();
                let change = ed.change(f, vec![src.remove(i, i)], &seq)?;
                let live = ed.place(ui, node, None);
                let left: Vec<NodeId> = ed.st.selection.iter().copied().filter(|s| !ui.context().tree().is_ancestor(node, *s)).collect();
                ed.commit(ui, "Delete", vec![change], vec![live], Some(left), None);
            }
            Ok(())
        })
    }

    /// Put `nodes` (siblings that follow each other) into a new
    /// container: `row`, `column`, `grid`, or an element type's name.
    /// Returns the container.
    pub fn wrap(&mut self, ui: &mut Ui, nodes: &[NodeId], container: &str) -> Res<NodeId> {
        let mut at: Vec<(usize, usize, NodeId)> = Vec::new();
        for &n in nodes {
            let (f, i) = self.element(ui, n)?;
            at.push((f, i, n));
        }
        at.sort();
        at.dedup();
        let Some(&(f, first, first_node)) = at.first() else { return Err("nothing is selected to wrap".into()) };
        let src = &self.st.files[f].src;
        let Some(parent) = src.doc.nodes[first].parent else { return Err("the root element of a file cannot be wrapped".into()) };
        let siblings = src.kids(parent);
        let start = siblings.iter().position(|&c| c == first).unwrap_or(0);
        let together = at.iter().enumerate().all(|(k, &(of, i, _))| of == f && siblings.get(start + k) == Some(&i));
        if !together {
            return Err("only elements that follow each other in one parent can be wrapped together".into());
        }
        let last = at[at.len() - 1].1;
        let (open, close) = container_tags(container);
        let (seq, pos) = Editor::seq_with(src, src.order().into_iter().map(Some).collect(), Place::Before(first), vec![None]);
        let mut change = self.change(f, vec![src.wrap(first, last, &open, &close)], &seq)?;
        let shell = format!("{open}{close}");
        let wrapper = Editor::build(ui, &shell)?;
        Editor::adopt(ui, wrapper, &Src::parse(shell)?, &change.order[pos..=pos], &mut change.snap);
        let Some(live_parent) = self.live_parent(ui, first_node) else {
            let _ = ui.destroy(wrapper);
            return Err(format!("{} has no parent from the same markup", ui.describe(first_node)));
        };
        let mut live = vec![self.place(ui, wrapper, Some((live_parent, Some(first_node))))];
        for &(_, _, n) in &at {
            live.push(self.place(ui, n, Some((wrapper, None))));
        }
        self.commit(ui, "Wrap", vec![change], live, Some(vec![wrapper]), None);
        Ok(wrapper)
    }

    /// Put what is inside `node` in its place, and take `node` away.
    /// Returns what was inside.
    pub fn unwrap(&mut self, ui: &mut Ui, node: NodeId) -> Res<Vec<NodeId>> {
        let (f, i) = self.element(ui, node)?;
        let src = &self.st.files[f].src;
        if src.doc.nodes[i].parent.is_none() {
            return Err("the root element of a file cannot be unwrapped".into());
        }
        let Some(edit) = src.unwrap(i) else {
            return self.remove(ui, &[node]).map(|()| Vec::new());
        };
        let seq: Vec<Option<usize>> = src.order().into_iter().filter(|&n| n != i).map(Some).collect();
        let change = self.change(f, vec![edit], &seq)?;
        let inside: Vec<NodeId> = child_list(ui, node).into_iter().filter(|&c| self.resolve(ui, c).is_some_and(|(cf, ci)| cf == f && self.st.files[f].src.doc.nodes[ci].parent == Some(i))).collect();
        let Some(parent) = self.live_parent(ui, node) else { return Err(format!("{} has no parent from the same markup", ui.describe(node))) };
        let mut live: Vec<Live> = Vec::new();
        for &c in &inside {
            live.push(self.place(ui, c, Some((parent, Some(node)))));
        }
        live.push(self.place(ui, node, None));
        self.commit(ui, "Unwrap", vec![change], live, Some(inside.clone()), None);
        Ok(inside)
    }

    // ---- classes and components --------------------------------------------------------

    /// Make a CSS rule `.class` from the `style` attribute of `node`:
    /// the declarations go to the rule, the element gets the class and
    /// loses the attribute. The rule is written to a stylesheet file at
    /// [`Editor::save`]. Returns the rule as a style target.
    pub fn extract_class(&mut self, ui: &mut Ui, node: NodeId, class: &str) -> Res<StyleTarget> {
        let (f, i) = self.element(ui, node)?;
        if class.is_empty() || !class.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') || class.starts_with(|c: char| c.is_ascii_digit()) {
            return Err(format!("'{class}' is not a class name (letters, digits, - and _)"));
        }
        let src = &self.st.files[f].src;
        let decls = decls_of(&src.attr_value(i, "style").unwrap_or_default());
        if decls.is_empty() {
            return Err(format!("{} has no style attribute to make a class from", ui.describe(node)));
        }
        let mut classes = src.attr_value(i, "class").unwrap_or_default();
        if !classes.split_whitespace().any(|c| c == class) {
            classes = format!("{classes} {class}").trim().to_string();
        }
        self.group(ui, "Extract to class", |ed, ui| {
            let before = ui.style_edits().to_vec();
            let target = ui.add_style_rule(&format!(".{class}")).map_err(|d| d.to_string())?;
            for (name, value) in &decls {
                ui.edit_style(&target, name, EditChange::Set { value: value.clone(), important: false }).map_err(|e| format!("{name}: {e}"))?;
            }
            ed.record_styles(ui, before);
            ed.set_attribute(ui, node, "style", None)?;
            ed.set_attribute(ui, node, "class", Some(&classes))?;
            Ok(target)
        })
    }

    /// Keep a change of the live style edits as an undo step: `before`
    /// is the list (`Ui::style_edits`) before the change.
    pub fn record_styles(&mut self, ui: &Ui, before: Vec<StyleEdit>) {
        let after = ui.style_edits().to_vec();
        if before != after {
            self.st.version += 1;
            self.undo.record(Step { label: "Change a style".into(), files: Vec::new(), langs: Vec::new(), live: vec![Live::Styles { before, after }], sel: None, key: Some(1) });
        }
    }

    /// Make a component from `node`: a new markup file with
    /// `<component name="..." scoped>`, and an instance in the node's place.
    ///
    /// - A container (a `box`, a `toolbar`...) becomes the component
    ///   itself (`base`), with what is inside it as the template. Its
    ///   attributes named in `props`, and `id`, stay on the instance; the
    ///   others are the component's defaults.
    /// - An element that holds text becomes the template of a `box`
    ///   component. Its attributes named in `props` become props of the
    ///   component: the template shows them, the instance sets them.
    ///
    /// `file`: the asset path of the new file (default
    /// `components/<name>.rfml` beside the page). Returns the instance
    /// and the file.
    pub fn save_as_component(&mut self, ui: &mut Ui, node: NodeId, name: &str, props: &[String], file: Option<&str>) -> Res<(NodeId, String)> {
        let (f, i) = self.element(ui, node)?;
        let valid = !name.is_empty() && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !valid {
            return Err(format!("'{name}' is not a component name (lowercase letters, digits and -)"));
        }
        if ui.context().lookup_atom(name).is_some_and(|a| ui.context().registry().find(a).is_some()) {
            return Err(format!("there is an element type '{name}' already"));
        }
        let src = &self.st.files[f].src;
        let NodeKind::Element { tag, attrs } = &src.doc.nodes[i].kind else { return Err("loose text cannot be a component: wrap it first".into()) };
        let Some(page_root) = src.doc.roots.iter().copied().find(|&r| src.doc.nodes[r].tag().is_some()).filter(|&r| r != i) else {
            return Err("the root element of a file cannot become a component".into());
        };
        let folder = self.st.files[f].asset.as_deref().and_then(|a| a.rsplit_once('/')).map(|(dir, _)| format!("{dir}/")).unwrap_or_default();
        let path = file.map(str::to_string).unwrap_or_else(|| format!("{folder}components/{name}.rfml"));
        if self.st.files.iter().any(|x| x.key == path) || ui.read_asset(&path).is_some() {
            return Err(format!("{path} is there already: give another name or file"));
        }
        // the attributes as written, by name
        let written = |k: usize| -> String {
            let span = src.doc.spans.as_ref().map(|s| s.attrs_of(i)[k].attr.range()).unwrap_or_default();
            format!(" {}", &src.text[span])
        };
        let reserved = ["name", "props", "actions", "base", "doc"];
        let children = src.kids(i);
        let holds_text = children.iter().any(|&c| src.doc.nodes[c].text().is_some());
        let (mut on_component, mut on_instance, mut declared) = (String::new(), String::new(), Vec::new());
        let template = if holds_text {
            // the element is the template; chosen attributes become props
            let mut text = src.node_text(i, i);
            for (k, a) in attrs.iter().enumerate() {
                let AttrValue::String(value) = &a.value else { continue };
                if a.name == "id" {
                    continue;
                }
                if props.contains(&a.name) && !reserved.contains(&a.name.as_str()) && !value.contains('\'') {
                    declared.push(format!("{}='{value}'", a.name));
                    on_instance.push_str(&written(k));
                    text = text.replacen(written(k).trim_start(), &format!("{}=\"{{{}}}\"", a.name, a.name), 1);
                }
            }
            text
        } else {
            for (k, a) in attrs.iter().enumerate() {
                let stays = a.name == "id" || props.contains(&a.name) || reserved.contains(&a.name.as_str()) || matches!(a.value, AttrValue::Binding(_));
                if stays { &mut on_instance } else { &mut on_component }.push_str(&written(k));
            }
            if tag != "box" {
                on_component = format!(" base=\"{tag}\"{on_component}");
            }
            match (children.first(), children.last()) {
                (Some(&a), Some(&b)) => src.node_text(a, b),
                _ => String::new(),
            }
        };
        if !declared.is_empty() {
            on_component = format!(" props=\"{}\"{on_component}", declared.join(" "));
        }
        let body = if template.is_empty() { String::new() } else { format!("  {}\n", indent(&template, "  ")) };
        let component = format!("<component name=\"{name}\" scoped{on_component}>\n{body}</component>\n");
        let instance = format!("<{name}{on_instance}/>");
        // the page: a link to the file, and the instance in the element's place
        let mut edits = vec![TextEdit { range: src.range(i), text: instance.clone() }];
        if !src.doc.component_links.iter().any(|l| l.href == path) {
            edits.push(src.insert_first(page_root, &format!("<link rel=\"component\" href=\"{path}\"/>")));
        }
        let block = src.subtree(i);
        let mut seq: Vec<Option<usize>> = src.order().into_iter().filter(|n| !block.contains(n) || *n == i).map(Some).collect();
        let pos = seq.iter().position(|&t| t == Some(i)).expect("the element is in its file");
        seq[pos] = None;
        let mut page = self.change(f, edits, &seq)?;
        Src::parse(component.clone()).map_err(|e| format!("the component does not parse: {e}"))?;
        let Some(parent) = self.live_parent(ui, node) else { return Err(format!("{} has no parent from the same markup", ui.describe(node))) };
        ui.load_components(&component).map_err(|d| format!("the component does not load: {}", d.first().map(|d| d.to_string()).unwrap_or_default()))?;
        let new = Editor::build(ui, &instance)?;
        Editor::adopt(ui, new, &Src::parse(instance)?, &page.order[pos..=pos], &mut page.snap);
        // the new file, empty before this step
        let empty = Src::parse(String::new())?;
        self.st.files.push(File { key: path.clone(), asset: Some(path.clone()), saved: String::new(), src: empty, snap: Arc::new(Snap { maps: vec![Vec::new()], ..Snap::default() }), starts: Vec::new(), saves: 0 });
        let count = Src::parse(component.clone())?.doc.nodes.len();
        let file_change = Change { file: self.st.files.len() - 1, snap: Snap { text: component, maps: vec![vec![None; 0]; 1], own: Vec::new(), base: 0 }, order: (0..count).collect() };
        let live = vec![self.place(ui, new, Some((parent, Some(node)))), self.place(ui, node, None)];
        self.commit(ui, "Save as component", vec![page, file_change], live, Some(vec![new]), None);
        Ok((new, path))
    }

    // ---- translations ------------------------------------------------------------------

    /// The editor's text of the file of language `code`, read when first
    /// needed: from its asset file, or (a language the app gave in code)
    /// its table as text. A file that changed on disk starts again from
    /// the disk.
    fn lang_file(&mut self, ui: &Ui, code: &str) -> Res<usize> {
        let table = ui.language_table(code).ok_or_else(|| format!("no language '{code}' is loaded (known: {})", ui.language_codes().join(", ")))?;
        let asset = ui.language_file_of(code).map(str::to_string);
        let disk = asset.as_ref().and_then(|a| ui.read_asset(a)).map(|b| String::from_utf8_lossy(&b).into_owned());
        if let Some(f) = self.st.langs.iter().position(|l| l.code == code && l.asset == asset) {
            let file = &mut self.st.langs[f];
            if let Some(disk) = disk.filter(|d| *d != file.saved) {
                // changed by another program: start again from the disk
                if file.text != file.saved {
                    self.st.notes.push(format!("{} changed on disk: the changes to it that were not saved are gone", file.key));
                }
                (file.saved, file.text) = (disk.clone(), disk);
                self.undo.clear();
                self.saved_at = 0;
            }
            return Ok(f);
        }
        let text = disk.unwrap_or_else(|| crate::lang::render(table));
        let key = asset.clone().unwrap_or_else(|| format!("lang:{code}"));
        self.st.langs.push(LangFile { code: code.to_string(), key, asset, saved: text.clone(), text });
        Ok(self.st.langs.len() - 1)
    }

    /// Give `key` the text `text` in language `code` (`None`: the active
    /// language): every node that shows the key changes at once, and the
    /// line of the key in the language's file changes (a key the file
    /// does not have gets a line beside the keys like it). One undo step;
    /// typing into a field makes one step. Returns the file: an asset
    /// path, or `lang:<code>` for a language the app gave in code.
    pub fn set_translation(&mut self, ui: &mut Ui, code: Option<&str>, key: &str, text: &str) -> Res<String> {
        let code = match code {
            Some(c) => c.to_string(),
            None => ui.language().map(str::to_string).ok_or("no language is active: give the language's code")?,
        };
        if key.is_empty() || key.contains('=') || key.contains(char::is_whitespace) || key.starts_with('#') {
            return Err(format!("'{key}' is not a language key (no spaces, no '=')"));
        }
        let f = self.lang_file(ui, &code)?;
        // (as the file will read back: one line, no space at the ends)
        let value = text.trim().replace("\r\n", "\n");
        let before = ui.language_table(&code).and_then(|t| t.get(key).cloned());
        let old: Arc<str> = Arc::from(self.st.langs[f].text.as_str());
        let new: Arc<str> = Arc::from(apply(&old, vec![crate::lang::set_value(&old, key, &value)]).as_str());
        if before.as_deref() == Some(value.as_str()) && old == new {
            return Ok(self.st.langs[f].key.clone());
        }
        ui.set_translation(&code, key, Some(&value))?;
        self.st.langs[f].text = new.to_string();
        self.st.version += 1;
        let live = Live::Lang { code: code.clone(), key: key.to_string(), before, after: Some(value) };
        let merge = key_of(NodeId(u64::MAX), &format!("{code}:{key}"));
        self.undo.record(Step { label: format!("Translate {key}"), files: Vec::new(), langs: vec![(f, old, new)], live: vec![live], sel: None, key: merge });
        Ok(self.st.langs[f].key.clone())
    }

    /// "Edit only this node": `node` no longer takes property `name` from
    /// a language key. Its `<name>-key` attribute goes, and `name` gets
    /// `text`, in the UI and in the markup. One undo step.
    pub fn set_own_text(&mut self, ui: &mut Ui, node: NodeId, name: &str, text: &str) -> Res<()> {
        let key_prop = format!("{name}-key");
        self.group(ui, &format!("Set {name}"), |ed, ui| {
            ed.set_attribute(ui, node, &key_prop, None)?;
            ed.set_attribute(ui, node, name, Some(text))
        })
    }

    /// The file a language's changes go to: its asset path, or
    /// `lang:<code>` when the app gave it in code (it cannot be saved;
    /// [`Editor::export`] writes it). And whether it can be written.
    pub fn language_target(&self, ui: &Ui, code: &str) -> (String, bool) {
        match ui.language_file_of(code) {
            Some(f) => (f.to_string(), Editor::path_of(ui, f).is_some()),
            None => (format!("lang:{code}"), false),
        }
    }

    // ---- diff, save, undo --------------------------------------------------------------

    /// The file new CSS rules go to: the one that was set, else a CSS
    /// file with the name of a markup file (`page.css` for `page.rfml`),
    /// else the first CSS file that can be written.
    fn new_rule_file(&self, ui: &Ui) -> Option<String> {
        if let Some(f) = &self.rule_file {
            return Some(f.clone());
        }
        let sheets: Vec<String> = ui.stylesheet_files().into_iter().filter(|f| f.ends_with(".css")).collect();
        let stem = |f: &str| f.rsplit_once('.').map_or(f, |(s, _)| s).to_string();
        let pages: Vec<String> = self.st.files.iter().filter_map(|f| f.asset.as_deref().map(stem)).collect();
        sheets.iter().find(|s| pages.contains(&stem(s))).or_else(|| sheets.iter().find(|s| ui.asset_file_path(s).is_some())).or(sheets.first()).cloned()
    }

    /// The live rule edits as new texts of the files they belong to.
    fn bake(&self, ui: &Ui) -> Baked {
        let mut baked = Baked::default();
        let mut per_file: Vec<(String, Vec<RuleChange>)> = Vec::new();
        let mut targets: Vec<&StyleTarget> = Vec::new();
        let is_saved = |e: &StyleEdit| self.st.saved_style.iter().any(|(t, n, v, off)| *t == e.target && *n == e.name && *v == e.value && *off == e.disabled);
        for e in ui.style_edits().iter().filter(|e| !is_saved(e)) {
            if !targets.contains(&&e.target) {
                targets.push(&e.target);
            }
        }
        for target in targets {
            let Some(rule) = ui.style_of(target) else { continue };
            let decls: Vec<DeclChange> = ui.style_edits().iter().filter(|e| e.target == *target && !is_saved(e)).map(|e| DeclChange { name: e.name.clone(), value: e.value.clone(), disabled: e.disabled }).collect();
            let place = match target {
                StyleTarget::Node(n) => Err(format!("the style of {} was changed outside the editor: set it again in editor mode", ui.describe(*n))),
                StyleTarget::Rule { .. } if rule.sheet == TOOL_SHEET => self.new_rule_file(ui).map(|f| (f, None)).ok_or_else(|| format!("the new rule '{}' has no stylesheet file to go to: the app has none (give one with the 'file' parameter)", rule.selectors)),
                StyleTarget::Rule { .. } => match (&rule.file, rule.file_rule) {
                    // (text given in code with the name of its file, `Ui::set_stylesheet_from`: a name only)
                    (Some(f), Some(_)) if !ui.stylesheet_files().contains(f) && !self.st.files.iter().any(|m| m.key == *f) => {
                        Err(format!("the rule '{}' is in {f}, which the app gave as text in code (built into the program): it has no file to write", rule.selectors))
                    }
                    (Some(f), Some(k)) => Ok((f.clone(), Some(k))),
                    _ => Err(format!("the rule '{}' is in the stylesheet '{}', which the app gave as text in code: it has no file", rule.selectors, rule.sheet)),
                },
            };
            match place {
                Ok((file, file_rule)) => {
                    let k = per_file.iter().position(|(f, _)| *f == file).unwrap_or_else(|| {
                        per_file.push((file.clone(), Vec::new()));
                        per_file.len() - 1
                    });
                    per_file[k].1.push(RuleChange { file_rule, selectors: rule.selectors.clone(), media: rule.media.clone(), decls });
                    for e in ui.style_edits().iter().filter(|e| e.target == *target && !is_saved(e)) {
                        baked.edits.push((k, e.target.clone(), e.name.clone()));
                    }
                }
                Err(why) => baked.unwritten.push(why),
            }
        }
        for (file, changes) in per_file {
            let markup = self.st.files.iter().find(|f| f.key == file);
            let old = match markup {
                Some(m) => m.snap.text.clone(),
                None => ui.read_asset(&file).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default(),
            };
            let is_markup = markup.is_some() || !file.ends_with(".css");
            let new = if is_markup { css::bake_markup(&old, &changes) } else { css::bake_css(&old, &changes) };
            match new {
                Ok(new) => baked.files.push((file, old, new, is_markup)),
                Err(why) => {
                    baked.unwritten.push(format!("{file}: {why}"));
                    baked.files.push((file, old.clone(), old, is_markup));
                }
            }
        }
        baked
    }

    /// The texts that differ from what is saved: file, saved text, new
    /// text, and whether the file is new.
    fn pending(&self, ui: &Ui) -> (Vec<(String, String, String)>, Baked) {
        let baked = self.bake(ui);
        let mut out: Vec<(String, String, String)> = self.st.files.iter().map(|f| (f.key.clone(), f.saved.clone(), f.snap.text.clone())).collect();
        out.extend(self.st.langs.iter().map(|l| (l.key.clone(), l.saved.clone(), l.text.clone())));
        for (file, old, new, _) in &baked.files {
            match out.iter_mut().find(|(k, ..)| k == file) {
                Some(entry) => entry.2 = new.clone(),
                None => out.push((file.clone(), old.clone(), new.clone())),
            }
        }
        out.retain(|(_, saved, new)| saved != new);
        (out, baked)
    }

    /// Where a file of the editor is written: `None` for text in code and
    /// for files of a bundle or a URL.
    fn path_of(ui: &Ui, file: &str) -> Option<PathBuf> {
        if file.starts_with("inline:") || file.starts_with("lang:") { None } else { ui.asset_file_path(file) }
    }

    /// What [`Editor::save`] would write: one diff per changed file, and
    /// the changes that have no file to go to, as messages.
    pub fn diff(&self, ui: &Ui) -> (Vec<FileDiff>, Vec<String>) {
        let (pending, baked) = self.pending(ui);
        let diffs = pending.into_iter().map(|(file, saved, new)| FileDiff { path: Editor::path_of(ui, &file), new: saved.is_empty() && ui.read_asset(&file).is_none(), diff: css::unified(&file, &saved, &new), file }).collect();
        (diffs, baked.unwritten)
    }

    /// Write every changed file that can be written. Markup files keep
    /// their nodes (the app's tree is the edited tree already);
    /// stylesheets are loaded again by the hot reload, and their live
    /// edits end. Files of a bundle, of a URL, or text in code are
    /// skipped: [`Editor::export`] writes them somewhere else.
    pub fn save(&mut self, ui: &mut Ui) -> SaveReport {
        let (pending, baked) = self.pending(ui);
        let mut report = SaveReport::default();
        report.skipped.extend(baked.unwritten.iter().map(|w| (String::new(), w.clone())));
        let mut written: Vec<String> = Vec::new();
        for (file, _, new) in pending {
            let Some(path) = Editor::path_of(ui, &file) else {
                let why = match file.split_once(':') {
                    Some(("inline", _)) => "the markup was given as text in code".to_string(),
                    Some(("lang", code)) => format!("the language '{code}' was given as text in code (Ui::set_language_text), not loaded from a file (Ui::load_language_file)"),
                    _ => "the file is in a bundle or comes from a URL".to_string(),
                };
                report.skipped.push((file, format!("{why}: it cannot be written; use Editor.export to write it to a file")));
                continue;
            };
            let done = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, &new));
            if let Err(e) = done {
                report.skipped.push((file, format!("{}: {e}", path.display())));
                continue;
            }
            if let Some(l) = self.st.langs.iter_mut().find(|l| l.key == file) {
                // (the table has the text already: hot reload need not read it)
                l.saved = new.clone();
                ui.asset_written(&file);
            }
            if let Some(f) = self.st.files.iter().position(|x| x.key == file) {
                // the text with the style edits of its <style> blocks; the saved text is the base of the tables now
                let entry = &mut self.st.files[f];
                entry.saves += 1;
                let mut snap = (*entry.snap).clone();
                if snap.text != new {
                    snap.text = new.clone();
                }
                let count = Src::parse(new.clone()).map_or(0, |s| s.doc.nodes.len());
                (snap.maps[0], snap.base) = (identity(count), entry.saves);
                entry.saved = new;
                self.st.install(f, Arc::new(snap));
                // the app's tree shows this text already: no reload
                ui.asset_written(&file);
            }
            written.push(file);
        }
        // stylesheets load again from the files; the edits that are in them now end
        ui.check_assets();
        for (k, target, name) in &baked.edits {
            let (file, _, _, is_markup) = &baked.files[*k];
            if !written.contains(file) {
                continue;
            }
            let Some(e) = ui.style_edits().iter().find(|e| e.target == *target && e.name == *name).cloned() else { continue };
            if *is_markup || matches!(target, StyleTarget::Rule { sheet, .. } if sheet == TOOL_SHEET) {
                // (the sheet of the markup is not loaded again, and an added rule has no file of its own: the edit stays and counts as saved)
                self.st.saved_style.push((e.target, e.name, e.value, e.disabled));
            } else {
                ui.revert_style_edit(e.id);
            }
        }
        self.saved_at = self.undo.undo_count();
        self.undo.mark_clean();
        self.st.version += 1;
        report.saved = written;
        report
    }

    /// Write the text of one file as the editor has it now to `path`
    /// (any place on disk): for markup that cannot be saved where it
    /// came from.
    pub fn export(&self, ui: &Ui, file: &str, path: &std::path::Path) -> Res<()> {
        let (pending, _) = self.pending(ui);
        let text = pending
            .iter()
            .find(|(k, ..)| k == file)
            .map(|(_, _, new)| new.clone())
            .or_else(|| self.st.files.iter().find(|f| f.key == file).map(|f| f.snap.text.clone()))
            .or_else(|| self.st.langs.iter().find(|l| l.key == file).map(|l| l.text.clone()));
        let text = text.ok_or_else(|| format!("the editor has no file '{file}' (Editor.diff lists the changed files)"))?;
        path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, text)).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Take back everything since the last save.
    pub fn revert(&mut self, ui: &mut Ui) {
        while self.undo.undo_count() > self.saved_at && self.undo(ui) {}
        while self.undo.undo_count() < self.saved_at && self.redo(ui) {}
    }

    pub fn undo(&mut self, ui: &mut Ui) -> bool {
        let done = self.undo.undo(&mut Cx { ui, st: &mut self.st });
        self.after_history(ui);
        done
    }

    pub fn redo(&mut self, ui: &mut Ui) -> bool {
        let done = self.undo.redo(&mut Cx { ui, st: &mut self.st });
        self.after_history(ui);
        done
    }

    fn after_history(&mut self, ui: &mut Ui) {
        self.st.selection.retain(|n| ui.context().node(*n).is_some_and(|x| x.parent.is_some()) || ui.context().root() == Some(*n));
        self.st.sweep(ui);
    }

    pub fn status(&self, ui: &Ui) -> Status {
        let dirty = self.st.files.iter().any(|f| f.saved != f.snap.text) || self.st.langs.iter().any(|l| l.saved != l.text) || !self.bake(ui).edits.is_empty();
        Status { selection: self.st.selection.clone(), undo: self.undo.undo_label().map(str::to_string), redo: self.undo.redo_label().map(str::to_string), dirty, notes: self.st.notes.clone() }
    }

    /// The editor ends: the nodes its undo steps kept are destroyed.
    pub fn close(&mut self, ui: &mut Ui) {
        self.undo.clear();
        self.st.sweep(ui);
    }
}
