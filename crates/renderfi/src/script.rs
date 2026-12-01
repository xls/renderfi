//! Script sections and script hosts.
//!
//! ```html
//! <component name="counter" scoped props="count:int=0">
//!   <script type="text/angelscript">
//!     void inc(const Action &in a) { ... }
//!   </script>
//!   <button on-click="inc">Add</button>
//! </component>
//! ```
//!
//! renderfi runs no code. It keeps each `<script>` of a document or a
//! component as a [`ScriptSection`] (type, text, where the text is in its
//! file, what it belongs to) and gives it to the [`ScriptHost`] that the
//! app registered for its MIME type ([`Ui::register_script_host`]). The
//! host embeds a language (AngelScript, Lua, JavaScript ...) and is not
//! part of the engine. Markup with a `<script>` whose type has no host
//! does not load, and the error says how to register one.
//!
//! - **Load.** A section is loaded before the nodes of its document or
//!   component are built, so that it can register the widget types its
//!   markup uses. When the tree of a document is built, the function
//!   `ready` of its scripts is called (`ScriptCall::name == "ready"`, the
//!   action's node is the root).
//! - **Calls.** An action of a node inside a component (or a document)
//!   with scripts goes to them first: `on-click="inc"` calls `inc`. An
//!   action no script takes goes to the app as always. The app passes its
//!   actions through [`Ui::run_script_actions`].
//! - **Unload.** A document's sections are unloaded when its root is
//!   destroyed, a component's when it is defined again without them or
//!   with [`Ui::unload_component_scripts`].
//! - **Reload.** [`Ui::reload_script`] gives a section a new text (from an
//!   editor). Markup that is loaded again (hot reload) reloads the
//!   sections whose text changed and leaves the others running. When the
//!   host refuses the new text (it does not build), the old code keeps
//!   running.
//! - **Files.** `src="ui/page.as"` reads the text from the app's assets
//!   (a path from the asset root, like every path in markup).
//! - **Not trusted.** A sandboxed document (`load_document`) loads no
//!   script unless its policy lists the type (`DocumentPolicy::scripts`).
//!
//! - **Compile stages.** A host with a [`ScriptCompiler`] builds a text
//!   into an artifact (maybe on a worker thread) apart from starting it.
//!   Artifacts are kept in a cache by MIME type, compiler version and
//!   text, in memory, in a folder ([`Ui::set_script_cache_dir`]) and in
//!   the assets (made ahead of time: [`Ui::compile_scripts_ahead`]).
//!   `<script defer>` and `<script async>` build in the background.
//! - **Editor help.** A host can answer completion, hover and signature
//!   requests for its code ([`ScriptHost::complete`]); the code editor and
//!   the language server ask it through [`Ui::script_complete`].
//!
//! Without script sections all of this costs nothing: every hook starts
//! with a check of an empty list.

use crate::input::Action;
use crate::{Diagnostic, NodeId, Ui};
use rf_core::TypeId;
pub use rf_markup::ScriptTiming;
use rf_markup::{Pos, ScriptBlock};
use std::sync::Arc;

pub use crate::script_build::{ScriptArtifact, ScriptCompiler, ScriptJob};

/// The name of the call a document's scripts get when its tree is built.
pub const READY: &str = "ready";

/// A script section. Stays the same over reloads; 0 is no section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScriptId(pub u64);

/// One `<script>` of a document or a component, as the engine keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptSection {
    pub id: ScriptId,
    /// The `type` attribute in lower case: `text/angelscript`.
    pub mime: String,
    /// The text, as written (of the `src` file when there is one).
    pub source: String,
    /// The file the text is in: the markup file, or the `src` file. None:
    /// markup given in code.
    pub file: Option<String>,
    /// Where the text starts in `file` (line 1, column 1 for a `src` file).
    pub pos: Pos,
    /// The text came from a `src` file.
    pub external: bool,
    /// The component it belongs to (one script for all its instances), or
    /// None for a script of a document.
    pub component: Option<TypeId>,
    /// For a script of a document: the root node of the document (the
    /// container of a sandboxed one). Null while the document is built,
    /// and for scripts of components.
    pub root: NodeId,
    /// The container of the sandboxed document it is in. None: markup of
    /// the app itself.
    pub document: Option<NodeId>,
    /// Its number among the scripts of its document or component, from 0.
    pub index: u32,
    /// When it runs: now, `defer` or `async`.
    pub timing: ScriptTiming,
}

impl ScriptSection {
    /// A position in the text (line and column from 1) as a position in
    /// `file`: the line of a compiler error as a line of the `.rfml` file.
    pub fn locate(&self, line: u32, col: u32) -> Pos {
        let (line, col) = (line.max(1), col.max(1));
        if line == 1 { Pos { line: self.pos.line, col: self.pos.col + col - 1 } } else { Pos { line: self.pos.line + line - 1, col } }
    }

    /// A short name for messages: `counter.rfml:3` (file and first line),
    /// or `script 7` for markup given in code.
    pub fn name(&self) -> String {
        match &self.file {
            Some(f) if self.external => f.clone(),
            Some(f) => format!("{f}:{}", self.pos.line),
            None => format!("script {}", self.id.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScriptSeverity {
    Info,
    Warning,
    #[default]
    Error,
}

/// A problem in a script, from its host. `line` and `col` are positions
/// in the section's text, from 1 (0: not known).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptDiagnostic {
    pub severity: ScriptSeverity,
    pub line: u32,
    pub col: u32,
    pub message: String,
}

impl ScriptDiagnostic {
    pub fn error(line: u32, col: u32, message: impl Into<String>) -> ScriptDiagnostic {
        ScriptDiagnostic { severity: ScriptSeverity::Error, line, col, message: message.into() }
    }
}

/// A call of a script function by name.
#[derive(Clone, Copy, Debug)]
pub struct ScriptCall<'a> {
    /// The function: the action name (`inc` of `on-click="inc"`), or
    /// [`READY`].
    pub name: &'a str,
    /// The component instance the action came from. Null for a script of
    /// a document. The instance's props (`Ui::get`, `Ui::set`) are where a
    /// script keeps what belongs to one instance.
    pub instance: NodeId,
    /// The action: its node, event name, payload, pointer position.
    pub action: &'a Action,
}

/// The code an editor shows: a script section, or a script file of a host
/// (a file whose extension a host registered, [`ScriptHost::extensions`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptTarget {
    Section(ScriptId),
    /// A path, as the host knows its files (an asset path or a path on disk).
    File(String),
}

/// A question of an editor about a place in script code.
#[derive(Clone, Copy, Debug)]
pub struct ScriptQuery<'a> {
    /// The MIME type of the code.
    pub mime: &'a str,
    /// The section the code is, or None for a file.
    pub section: Option<&'a ScriptSection>,
    /// The file the code is in (for a section: its markup file or `src`
    /// file), if known.
    pub file: Option<&'a str>,
    /// The whole text as the editor has it now (it may differ from what
    /// runs).
    pub text: &'a str,
    /// The place: a byte offset into `text`.
    pub offset: usize,
    /// The character that asked (`.`, `(`), or None (Ctrl+Space, a word
    /// that started).
    pub trigger: Option<char>,
}

/// What a completion item is: the icon of the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScriptItemKind {
    #[default]
    Text,
    Keyword,
    Function,
    Method,
    Field,
    Property,
    Variable,
    Type,
    Interface,
    Enum,
    EnumMember,
    Constant,
    Namespace,
    /// A piece of code to put in: a method skeleton, a template.
    Snippet,
}

/// One item of a completion list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptItem {
    pub label: String,
    pub kind: ScriptItemKind,
    /// A short text at the right: a type, a declaration.
    pub detail: String,
    /// What goes in; empty: the label.
    pub insert: String,
    /// Shown beside the list while the item is selected (Markdown-like
    /// rich text: a line is a paragraph, `#` a heading, ``` a code block).
    pub doc: String,
    /// The caret goes this many bytes before the end of the inserted text
    /// (into the body of a method skeleton).
    pub caret_back: usize,
}

impl ScriptItem {
    pub fn new(label: impl Into<String>, kind: ScriptItemKind) -> ScriptItem {
        ScriptItem { label: label.into(), kind, ..Default::default() }
    }
}

/// A completion list: the items replace the text from `start` to the place
/// of the query.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptCompletions {
    pub start: usize,
    pub items: Vec<ScriptItem>,
}

/// The doc of the thing at a place: the bytes `start..end` of the text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptHover {
    pub start: usize,
    pub end: usize,
    /// Markdown-like rich text.
    pub text: String,
}

/// Signature help inside the parentheses of a call.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptSignature {
    /// The declaration: `void setProperty(Node node, const string &in name, const Value &in value)`.
    pub label: String,
    /// Where each parameter is in `label` (bytes).
    pub params: Vec<(usize, usize)>,
    /// The parameter the caret is in.
    pub active: usize,
    pub doc: String,
}

/// The code that runs the scripts of one language. The app registers it
/// for the MIME types it takes ([`Ui::register_script_host`]).
///
/// The methods take `&self`: a host can be called again from inside one
/// of its own calls (a script that loads markup with a script section).
/// Keep changing state in a `Mutex` or an atomic, and do not hold a lock
/// while calling into the `Ui`. A section comes as an `Arc`, so a host
/// can keep it without a copy of the text.
pub trait ScriptHost: Send + Sync {
    /// Build and start a section. It is called before the nodes of the
    /// section's document or component are built. Err: the problems, with
    /// positions in the section's text; the section stays known and not
    /// running, and a later [`Ui::reload_script`] calls `load` again.
    fn load(&self, ui: &mut Ui, section: &Arc<ScriptSection>) -> Result<(), Vec<ScriptDiagnostic>>;

    /// Stop a running section and free what belongs to it.
    fn unload(&self, ui: &mut Ui, section: &Arc<ScriptSection>);

    /// A running section has a new text (`section.source`; `old_source`
    /// is the text before). Keep the state of the old code where the
    /// language can. Err: the new text does not build; the old code must
    /// keep running.
    fn reload(&self, ui: &mut Ui, section: &Arc<ScriptSection>, old_source: &str) -> Result<(), Vec<ScriptDiagnostic>>;

    /// Call the function `call.name` of a running section. False: the
    /// script has no such function (the action then goes on to the next
    /// script, and at last to the app).
    fn call(&self, ui: &mut Ui, section: &Arc<ScriptSection>, call: &ScriptCall) -> bool;

    // ---- compile stages (optional) ----

    /// The compile stage of this host, if its language compiles. The
    /// engine then builds a text with it (from the cache when it can, on a
    /// worker thread for `defer` and `async`) and gives the artifact to
    /// [`ScriptHost::start`]. None (the default): `load` and `reload`
    /// build and start in one step.
    fn compiler(&self) -> Option<Arc<dyn ScriptCompiler>> {
        None
    }

    /// Start a section from what its [`ScriptCompiler`] made, on the owner
    /// thread. `old_source` is Some for a reload: the section runs
    /// already; keep its state. Called only for a host with a compiler.
    fn start(&self, ui: &mut Ui, section: &Arc<ScriptSection>, artifact: ScriptArtifact, old_source: Option<&str>) -> Result<(), Vec<ScriptDiagnostic>> {
        let _ = artifact;
        match old_source {
            Some(old) => self.reload(ui, section, old),
            None => self.load(ui, section),
        }
    }

    /// A text of a section did not compile: the problems that the engine
    /// keeps as the section's diagnostics. For a host that keeps its own
    /// list of problems too (the C API does). The default does nothing.
    fn compile_failed(&self, ui: &mut Ui, section: &Arc<ScriptSection>, problems: &[ScriptDiagnostic]) {
        let _ = (ui, section, problems);
    }

    // ---- editor help (optional) ----

    /// The file extensions of the host's script files (`as` for
    /// `plugin.as`). An editor or a language server that shows such a
    /// file asks this host. Read once, when the host is registered.
    fn extensions(&self) -> Vec<String> {
        Vec::new()
    }

    /// What can be typed at the place of the query. None: nothing.
    fn complete(&self, ui: &mut Ui, query: &ScriptQuery) -> Option<ScriptCompletions> {
        let _ = (ui, query);
        None
    }

    /// The doc of the thing at the place of the query.
    fn hover(&self, ui: &mut Ui, query: &ScriptQuery) -> Option<ScriptHover> {
        let _ = (ui, query);
        None
    }

    /// The signature of the call that the place of the query is in.
    fn signature(&self, ui: &mut Ui, query: &ScriptQuery) -> Option<ScriptSignature> {
        let _ = (ui, query);
        None
    }
}

pub(crate) struct Entry {
    pub(crate) section: Arc<ScriptSection>,
    /// The host has it loaded.
    pub(crate) running: bool,
    /// The problems of the last load or reload, and what the host
    /// reported since.
    pub(crate) diags: Vec<ScriptDiagnostic>,
    /// The number of the background build that runs for it (`defer`,
    /// `async`), 0 when none runs.
    pub(crate) building: u64,
    /// A background build is done and waits for its turn to start.
    pub(crate) built: Option<crate::script_build::Built>,
    /// The markup around it is built (a deferred section starts after it).
    pub(crate) placed: bool,
}

impl Entry {
    fn new(section: Arc<ScriptSection>) -> Entry {
        Entry { section, running: false, diags: Vec::new(), building: 0, built: None, placed: false }
    }

    /// Built in the background and not started yet: actions for it wait.
    pub(crate) fn waiting(&self) -> bool {
        self.building != 0 || self.built.is_some()
    }
}

/// The most diagnostics kept per section.
const MAX_DIAGNOSTICS: usize = 64;

#[derive(Default)]
pub(crate) struct Scripts {
    /// One entry per MIME type.
    hosts: Vec<(String, Arc<dyn ScriptHost>)>,
    /// File extensions of hosts (lower case, no dot) and their MIME type.
    extensions: Vec<(String, String)>,
    pub(crate) entries: Vec<Entry>,
    next: u64,
    /// Compiled artifacts, and the background builds (script_build.rs).
    pub(crate) build: crate::script_build::Builds,
    /// Actions for sections that are built in the background: they wait
    /// until the section runs, in order.
    pub(crate) waiting: Vec<Action>,
    /// Markup is built again in place of this root (hot reload): its
    /// sections go on in the new tree.
    pub(crate) replacing: Option<NodeId>,
    /// Sections of documents whose tree was just built: `ready` is due.
    ready: Vec<ScriptId>,
    /// Actions of sandboxed documents with scripts, kept back from the
    /// app until `run_script_actions` offers them to the scripts.
    held: Vec<Action>,
}

impl Scripts {
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn index(&self, id: ScriptId) -> Option<usize> {
        self.entries.iter().position(|e| e.section.id == id)
    }

    pub(crate) fn host(&self, mime: &str) -> Option<Arc<dyn ScriptHost>> {
        self.hosts.iter().find(|(m, _)| m == mime).map(|(_, h)| h.clone())
    }

    /// Is `root` the root (or container) of a document with scripts?
    pub(crate) fn has_root(&self, root: NodeId) -> bool {
        !root.is_null() && self.entries.iter().any(|e| e.section.component.is_none() && e.section.root == root)
    }

    pub(crate) fn has_component(&self, ty: TypeId) -> bool {
        self.entries.iter().any(|e| e.section.component == Some(ty))
    }
}

/// A script block that passed the checks: its text is read, its type has a host.
pub(crate) struct Pending {
    mime: String,
    source: String,
    file: Option<String>,
    pos: Pos,
    external: bool,
    timing: ScriptTiming,
}

/// What `start_scripts` did, to finish or to take back.
#[derive(Default)]
pub(crate) struct Started {
    /// The sections of the new markup, in order.
    ids: Vec<ScriptId>,
    /// The ones that were not there before.
    fresh: Vec<ScriptId>,
    /// Sections of the old markup that the new one does not have.
    gone: Vec<ScriptId>,
    /// Sections that were there, as they were before.
    kept: Vec<Arc<ScriptSection>>,
}

/// The MIME types of JavaScript: what `<script>` means on a web page.
fn is_javascript(mime: &str) -> bool {
    matches!(mime, "text/javascript" | "application/javascript" | "module" | "text/ecmascript" | "application/ecmascript" | "application/x-javascript" | "text/jscript")
}

impl Ui {
    // ---- hosts ---------------------------------------------------------------

    /// Register the host of the script sections with these MIME types
    /// (`text/angelscript`). Do it before markup with such sections is
    /// loaded. Err: one of the types has a host already.
    pub fn register_script_host(&mut self, types: &[&str], host: Arc<dyn ScriptHost>) -> Result<(), String> {
        let types: Vec<String> = types.iter().map(|t| t.trim().to_ascii_lowercase()).collect();
        if types.is_empty() || types.iter().any(|t| t.is_empty() || t.contains(char::is_whitespace)) {
            return Err("register_script_host: give at least one MIME type like text/angelscript".into());
        }
        if let Some(t) = types.iter().find(|t| self.scripts.host(t).is_some()) {
            return Err(format!("register_script_host: '{t}' has a script host already"));
        }
        for ext in host.extensions() {
            let ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
            if !ext.is_empty() && !self.scripts.extensions.iter().any(|(e, _)| *e == ext) {
                self.scripts.extensions.push((ext, types[0].clone()));
            }
        }
        self.scripts.hosts.extend(types.into_iter().map(|t| (t, host.clone())));
        Ok(())
    }

    /// Take the host of a MIME type out. Its running sections are
    /// unloaded first. False: the type had no host.
    pub fn unregister_script_host(&mut self, mime: &str) -> bool {
        let mime = mime.trim().to_ascii_lowercase();
        if self.scripts.host(&mime).is_none() {
            return false;
        }
        let ids: Vec<ScriptId> = self.scripts.entries.iter().filter(|e| e.section.mime == mime).map(|e| e.section.id).collect();
        for id in ids {
            self.unload_script(id);
        }
        self.scripts.hosts.retain(|(m, _)| *m != mime);
        let hosts = &self.scripts.hosts;
        self.scripts.extensions.retain(|(_, m)| hosts.iter().any(|(h, _)| h == m));
        true
    }

    /// Is a host registered for this MIME type?
    pub fn has_script_host(&self, mime: &str) -> bool {
        self.scripts.host(&mime.trim().to_ascii_lowercase()).is_some()
    }

    // ---- sections ------------------------------------------------------------

    /// Is there any script section? (False costs nothing anywhere.)
    #[inline]
    pub fn has_scripts(&self) -> bool {
        !self.scripts.is_empty()
    }

    /// The script sections, in the order they were loaded.
    pub fn scripts(&self) -> Vec<Arc<ScriptSection>> {
        self.scripts.entries.iter().map(|e| e.section.clone()).collect()
    }

    pub fn script(&self, id: ScriptId) -> Option<&Arc<ScriptSection>> {
        self.scripts.index(id).map(|i| &self.scripts.entries[i].section)
    }

    /// Does the host have the section loaded? False after a first load
    /// that failed, until a reload builds.
    pub fn script_running(&self, id: ScriptId) -> bool {
        self.scripts.index(id).is_some_and(|i| self.scripts.entries[i].running)
    }

    /// The problems of the section's last load or reload, and what its
    /// host reported since ([`Ui::report_script_diagnostic`]). Positions
    /// are in the section's text; [`ScriptSection::locate`] gives the
    /// place in the file.
    pub fn script_diagnostics(&self, id: ScriptId) -> &[ScriptDiagnostic] {
        self.scripts.index(id).map_or(&[], |i| &self.scripts.entries[i].diags)
    }

    /// For hosts: add a problem of a section (an error while it runs).
    /// Errors and warnings are also warnings of the UI (`take_warnings`),
    /// with the file and the line in the file.
    pub fn report_script_diagnostic(&mut self, id: ScriptId, d: ScriptDiagnostic) {
        let Some(i) = self.scripts.index(id) else { return };
        let e = &mut self.scripts.entries[i];
        if d.severity != ScriptSeverity::Info {
            let at = e.section.locate(d.line, d.col);
            let place = if d.line == 0 { String::new() } else { format!(":{at}") };
            let name = e.section.file.clone().unwrap_or_else(|| e.section.name());
            self.frame.warn(format!("{name}{place}: {}", d.message));
        }
        if e.diags.len() == MAX_DIAGNOSTICS {
            e.diags.remove(0);
        }
        e.diags.push(d);
    }

    /// Give a section a new text and reload it now: what a code editor
    /// calls when the user stops typing. The markup file is not changed.
    /// Err: the problems the host found; the old code keeps running (a
    /// section that never built stays stopped).
    pub fn reload_script(&mut self, id: ScriptId, source: &str) -> Result<(), Vec<ScriptDiagnostic>> {
        let Some(i) = self.scripts.index(id) else { return Err(vec![ScriptDiagnostic::error(0, 0, "not a script section")]) };
        let e = &mut self.scripts.entries[i];
        if e.running && e.section.source == source {
            return Ok(());
        }
        let old = std::mem::replace(&mut Arc::make_mut(&mut e.section).source, source.to_string());
        let was_running = e.running;
        if self.load_script(id, was_running.then_some(old)) { Ok(()) } else { Err(self.script_diagnostics(id).to_vec()) }
    }

    /// Unload the scripts of a component (its type stays). For code that
    /// retires a component, like an owner of the C API.
    pub fn unload_component_scripts(&mut self, ty: TypeId) {
        if self.scripts.is_empty() {
            return;
        }
        let ids: Vec<ScriptId> = self.scripts.entries.iter().filter(|e| e.section.component == Some(ty)).map(|e| e.section.id).collect();
        for id in ids {
            self.unload_script(id);
        }
    }

    // ---- actions -------------------------------------------------------------

    /// Offer actions to the scripts: an action of a node inside a
    /// component or a document with running scripts calls the script
    /// function of its name, and leaves the list when a script has one.
    /// Call it with the actions of [`Ui::input`] and [`Ui::take_actions`]
    /// before the app handles them. Nothing happens without scripts.
    pub fn run_script_actions(&mut self, actions: &mut Vec<Action>) {
        if self.scripts.is_empty() {
            return;
        }
        // actions that waited for a section built in the background come
        // first; one whose section still builds waits on
        if !self.scripts.waiting.is_empty() && self.scripts.entries.iter().any(|e| !e.waiting()) {
            let mut back = Vec::new();
            for a in std::mem::take(&mut self.scripts.waiting) {
                if !self.script_action(&a) {
                    back.push(a);
                }
            }
            actions.splice(0..0, back);
        }
        let mut i = 0;
        while i < actions.len() {
            if self.script_action(&actions[i]) {
                actions.remove(i);
            } else {
                i += 1;
            }
        }
        // sandboxed documents: an action no script took still needs to be
        // in the policy's list to reach the app
        if !self.scripts.held.is_empty() {
            let mut held = std::mem::take(&mut self.scripts.held);
            held.retain(|a| !self.script_action(a));
            self.filter_actions_now(&mut held);
            actions.append(&mut held);
        }
    }

    /// Keep back the action of a sandboxed document with scripts (see
    /// `Scripts::held`). True: it was kept.
    pub(crate) fn hold_script_action(&mut self, a: &Action, container: NodeId) -> bool {
        if !self.scripts.has_root(container) {
            return false;
        }
        if self.scripts.held.len() < 1024 {
            self.scripts.held.push(a.clone());
        }
        true
    }

    /// The running sections an action of `node` goes to, nearest first,
    /// with the component instance for scripts of components.
    fn script_targets(&self, node: NodeId) -> Vec<(ScriptId, NodeId)> {
        let mut out = Vec::new();
        let entries = &self.scripts.entries;
        // the components the node is inside of, innermost first
        let mut n = node;
        for _ in 0..64 {
            let Some(host) = self.ctx.node(n).map(|x| x.host).filter(|h| !h.is_null()) else { break };
            if let Some(ty) = self.ctx.node(host).map(|x| x.ty) {
                out.extend(entries.iter().filter(|e| (e.running || e.waiting()) && e.section.component == Some(ty)).map(|e| (e.section.id, host)));
            }
            n = host;
        }
        // the documents above it
        if entries.iter().any(|e| e.section.component.is_none()) {
            let mut cur = Some(node);
            while let Some(c) = cur {
                out.extend(entries.iter().filter(|e| (e.running || e.waiting()) && e.section.component.is_none() && e.section.root == c).map(|e| (e.section.id, NodeId::default())));
                cur = self.ctx.node(c).and_then(|x| x.parent);
            }
        }
        out
    }

    /// Give an action to the scripts it belongs to. True: one took it.
    fn script_action(&mut self, a: &Action) -> bool {
        if a.name.is_empty() {
            return false;
        }
        for (id, instance) in self.script_targets(a.node) {
            if self.scripts.index(id).is_some_and(|i| self.scripts.entries[i].waiting()) {
                // its script is built in the background: the action waits
                // until it runs (run_script_actions offers it again)
                if self.scripts.waiting.len() < 1024 {
                    self.scripts.waiting.push(a.clone());
                }
                return true;
            }
            if self.call_script(id, &ScriptCall { name: &a.name, instance, action: a }) {
                return true;
            }
        }
        false
    }

    pub(crate) fn call_script(&mut self, id: ScriptId, call: &ScriptCall) -> bool {
        let Some(i) = self.scripts.index(id) else { return false };
        let e = &self.scripts.entries[i];
        if !e.running {
            return false;
        }
        let section = e.section.clone();
        let Some(host) = self.scripts.host(&section.mime) else { return false };
        host.call(self, &section, call)
    }

    // ---- loading (markup.rs, component.rs, sandbox.rs) ------------------------

    /// Check the script blocks of parsed markup from `file` and read their
    /// `src` files. `document`: the sandboxed document they are in.
    /// Nothing is loaded yet. Err: what is wrong, for the load to fail.
    pub(crate) fn prepare_scripts(&mut self, blocks: Vec<ScriptBlock>, file: Option<&str>, html: bool, document: Option<NodeId>) -> Result<Vec<Pending>, Vec<Diagnostic>> {
        let mut errors = Vec::new();
        let mut out = Vec::new();
        let allowed: Option<Vec<String>> = document.map(|c| self.document_policy(c).map(|p| p.scripts.iter().map(|s| s.to_ascii_lowercase()).collect()).unwrap_or_default());
        for b in blocks {
            let mut fail = |message: String| errors.push(Diagnostic { pos: b.tag_pos, message });
            // an HTML page: a <script> without a type is JavaScript
            let mime = if b.mime.is_empty() && html { "text/javascript".to_string() } else { b.mime.clone() };
            if mime.is_empty() {
                fail("<script> needs type=\"...\": the MIME type of a script language that has a host, like type=\"text/angelscript\" (renderfi runs no code itself; see docs/guide/scripting.md)".into());
                continue;
            }
            if let Some(allowed) = &allowed
                && !allowed.contains(&mime)
            {
                fail(format!("<script type=\"{mime}\">: script sections do not run in a document that is not trusted, and its policy does not allow '{mime}' (DocumentPolicy::allow_script, or RfDocumentPolicy.scripts in C)"));
                continue;
            }
            if self.scripts.host(&mime).is_none() {
                let known: Vec<&str> = self.scripts.hosts.iter().map(|(m, _)| m.as_str()).collect();
                let known = if known.is_empty() { "no script host is registered".to_string() } else { format!("hosts are registered for: {}", known.join(", ")) };
                let why = if is_javascript(&mime) {
                    format!("<script> holds JavaScript ('{mime}') and no script host is registered for it; renderfi runs no JavaScript itself. To port a web page: move the logic to app code and send it actions with on-* attributes, or write it for a script host that is registered (<script type=\"text/angelscript\">), or register a JavaScript host for '{mime}' (Ui::register_script_host, rfRegisterScriptHost in C). Now {known}")
                } else {
                    format!("<script type=\"{mime}\">: no script host is registered for '{mime}'. Register one before the markup is loaded (Ui::register_script_host in Rust, rfRegisterScriptHost in C; docs/guide/scripting.md), or remove the <script>. Now {known}")
                };
                // an HTML page loads without it, as a browser leaves out a
                // script it cannot run (a data block, JavaScript turned off)
                if html && document.is_none() {
                    self.frame.warn(format!("{}: {why}; the script is left out", b.tag_pos));
                } else {
                    fail(why);
                }
                continue;
            }
            let Some(src) = &b.src else {
                out.push(Pending { mime, source: b.text, file: file.map(str::to_string), pos: b.pos, external: false, timing: b.timing });
                continue;
            };
            if document.is_some() {
                fail("<script src>: a script of a document that is not trusted is written inside the <script> element (src loads no file here)".into());
                continue;
            }
            let path = match crate::assets::resolve(file, src) {
                Ok(p) if self.assets.is_sync(&p) => p,
                Ok(p) => {
                    fail(format!("<script src=\"{p}\">: a script file is read from the app's assets (a folder or a bundle), not from a URL"));
                    continue;
                }
                Err(e) => {
                    fail(format!("<script src>: {e}"));
                    continue;
                }
            };
            match self.read_asset(&path) {
                Some(bytes) => out.push(Pending { mime, source: String::from_utf8_lossy(&bytes).into_owned(), file: Some(path), pos: Pos { line: 1, col: 1 }, external: true, timing: b.timing }),
                None => fail(format!("<script src>: {path}: not found in the assets")),
            }
        }
        if errors.is_empty() { Ok(out) } else { Err(errors) }
    }

    /// Load the scripts of markup that is about to be built, against the
    /// sections the same component (`component`) or document (`root`: the
    /// container of a sandboxed document, or the root that is built again)
    /// had before: a section with the same text stays as it is, one with
    /// another text is reloaded, a new one is loaded. Finish with
    /// `scripts_built`, or take it back with `scripts_failed`.
    pub(crate) fn start_scripts(&mut self, pending: Vec<Pending>, component: Option<TypeId>, root: NodeId, document: Option<NodeId>) -> Started {
        let old: Vec<Arc<ScriptSection>> = match component {
            Some(ty) => self.scripts.entries.iter().filter(|e| e.section.component == Some(ty)).map(|e| e.section.clone()).collect(),
            None if root.is_null() => Vec::new(),
            None => self.scripts.entries.iter().filter(|e| e.section.component.is_none() && e.section.root == root).map(|e| e.section.clone()).collect(),
        };
        let mut st = Started::default();
        for (i, p) in pending.into_iter().enumerate() {
            let before = old.get(i).filter(|o| o.mime == p.mime);
            let id = before.map(|o| o.id).unwrap_or_else(|| {
                self.scripts.next += 1;
                ScriptId(self.scripts.next)
            });
            // (a document's root is set when its tree is built)
            let section = Arc::new(ScriptSection {
                id,
                mime: p.mime,
                source: p.source,
                file: p.file,
                pos: p.pos,
                external: p.external,
                component,
                root: before.map_or(document.unwrap_or_default(), |o| o.root),
                document,
                index: i as u32,
                timing: p.timing,
            });
            st.ids.push(id);
            if section.external
                && let Some(f) = section.file.clone()
            {
                self.watch_file(&f, crate::assets::Use::Script(id)); // hot reload (assets/watch.rs)
            }
            match before {
                Some(o) => {
                    st.kept.push(o.clone());
                    let Some(at) = self.scripts.index(id) else { continue };
                    let e = &mut self.scripts.entries[at];
                    e.section = section;
                    let (running, waiting) = (e.running, e.waiting());
                    if waiting && o.source != e.section.source {
                        // a background build of the old text: build the new one
                        (e.building, e.built) = (0, None);
                        self.build_in_background(id);
                    } else if (!running && !waiting) || (running && o.source != e.section.source) {
                        self.load_script(id, running.then(|| o.source.clone()));
                    }
                }
                None => {
                    st.fresh.push(id);
                    let timing = section.timing;
                    self.scripts.entries.push(Entry::new(section));
                    // defer and async: built in the background when the
                    // host compiles, else started when the markup is built
                    // (scripts_built)
                    if timing == ScriptTiming::Now {
                        self.load_script(id, None);
                    } else {
                        self.build_in_background(id);
                    }
                }
            }
        }
        st.gone = old.iter().filter(|o| !st.ids.contains(&o.id)).map(|o| o.id).collect();
        st
    }

    /// The markup of `st` is built: old sections it no longer has are
    /// unloaded, and the sections of a document get its `root`.
    pub(crate) fn scripts_built(&mut self, st: Started, root: NodeId) {
        for id in st.gone {
            self.unload_script(id);
        }
        for &id in &st.ids {
            let Some(i) = self.scripts.index(id) else { continue };
            let e = &mut self.scripts.entries[i];
            e.placed = true;
            if !root.is_null() {
                Arc::make_mut(&mut e.section).root = root;
            }
            // defer and async of a host that does not compile: started
            // now, after the markup is built
            let late = e.section.timing != ScriptTiming::Now && !e.running && !e.waiting();
            if late && st.fresh.contains(&id) {
                self.load_script(id, None);
            }
        }
        if !root.is_null() {
            let known: Vec<ScriptId> = st.ids.iter().copied().filter(|&id| self.scripts.index(id).is_some()).collect();
            self.scripts.ready.extend(known);
        }
        self.start_built(); // deferred sections whose build is done
    }

    /// The markup of `st` did not build: the sections that were loaded for
    /// it are unloaded again, and the ones that were there before get
    /// their old text back.
    pub(crate) fn scripts_failed(&mut self, st: Started) {
        for id in st.fresh {
            self.unload_script(id);
        }
        for old in st.kept {
            let Some(i) = self.scripts.index(old.id) else { continue };
            let e = &mut self.scripts.entries[i];
            let new = std::mem::replace(&mut e.section, old.clone());
            if e.running && new.source != old.source {
                self.load_script(old.id, Some(new.source.clone()));
            }
        }
    }

    /// Call `ready` of the document sections whose tree was just built.
    pub(crate) fn scripts_ready(&mut self) {
        for id in std::mem::take(&mut self.scripts.ready) {
            let Some(root) = self.script(id).map(|s| s.root) else { continue };
            let action = Action { name: READY.into(), event: READY, node: root, target: root, ..Default::default() };
            self.call_script(id, &ScriptCall { name: READY, instance: NodeId::default(), action: &action });
        }
    }

    /// Load (or, with the text before, reload) a section in its host.
    /// True: it runs the new text.
    pub(crate) fn load_script(&mut self, id: ScriptId, old_source: Option<String>) -> bool {
        let Some(i) = self.scripts.index(id) else { return false };
        let section = self.scripts.entries[i].section.clone();
        let Some(host) = self.scripts.host(&section.mime) else { return false };
        let e = &mut self.scripts.entries[i];
        e.diags.clear();
        // a background build of an older text is not wanted any more
        (e.building, e.built) = (0, None);
        let result = match host.compiler() {
            // build (or take from the cache), then start
            Some(compiler) => match self.build_now(&compiler, &section) {
                Ok(artifact) => host.start(self, &section, artifact, old_source.as_deref()),
                Err(problems) => {
                    host.compile_failed(self, &section, &problems);
                    Err(problems)
                }
            },
            None => match &old_source {
                Some(old) => host.reload(self, &section, old),
                None => host.load(self, &section),
            },
        };
        match result {
            Ok(()) => {
                // (the host may have unloaded it meanwhile)
                if let Some(i) = self.scripts.index(id) {
                    self.scripts.entries[i].running = true;
                }
                true
            }
            Err(diags) => {
                for d in diags {
                    self.report_script_diagnostic(id, d);
                }
                false
            }
        }
    }

    /// Forget a section; its host unloads it when it runs.
    fn unload_script(&mut self, id: ScriptId) {
        let Some(i) = self.scripts.index(id) else { return };
        let e = self.scripts.entries.remove(i);
        if e.running
            && let Some(host) = self.scripts.host(&e.section.mime)
        {
            host.unload(self, &e.section);
        }
    }

    /// Unload the sections of the document whose root or container is `root`.
    pub(crate) fn unload_document_scripts(&mut self, root: NodeId) {
        if self.scripts.is_empty() {
            return;
        }
        let ids: Vec<ScriptId> = self.scripts.entries.iter().filter(|e| e.section.component.is_none() && e.section.root == root).map(|e| e.section.id).collect();
        for id in ids {
            self.unload_script(id);
        }
    }

    /// At the start of `update`, when there are sections: the ones of
    /// documents whose root was destroyed are unloaded.
    pub(crate) fn scripts_before_update(&mut self) {
        if self.scripts.build.running() {
            self.poll_builds(); // defer and async sections built in the background
        }
        let gone: Vec<ScriptId> = self.scripts.entries.iter().filter(|e| !e.section.root.is_null() && self.ctx.node(e.section.root).is_none()).map(|e| e.section.id).collect();
        for id in gone {
            self.unload_script(id);
        }
    }

    /// The `src` file of a section changed on disk: reload it.
    pub(crate) fn script_file_changed(&mut self, id: ScriptId, path: &str) {
        if self.script(id).is_none_or(|s| !s.external || s.file.as_deref() != Some(path)) {
            return;
        }
        if let Some(bytes) = self.read_asset(path) {
            let _ = self.reload_script(id, &String::from_utf8_lossy(&bytes));
        }
    }
}

// ---- editor help ----------------------------------------------------------

/// What a query of an editor goes to: the host, the MIME type, the section
/// (or none for a file) and the file.
type QueryParts = (Arc<dyn ScriptHost>, String, Option<Arc<ScriptSection>>, Option<String>);

impl Ui {
    /// The MIME type of the host that registered the extension of `path`
    /// (`plugin.as` -> `text/angelscript`), if one did.
    pub fn script_type_of_file(&self, path: &str) -> Option<&str> {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let (_, ext) = name.rsplit_once('.')?;
        let ext = ext.to_ascii_lowercase();
        self.scripts.extensions.iter().find(|(e, _)| *e == ext).map(|(_, m)| m.as_str())
    }

    fn query_parts(&self, target: &ScriptTarget) -> Option<QueryParts> {
        match target {
            ScriptTarget::Section(id) => {
                let section = self.script(*id)?.clone();
                let host = self.scripts.host(&section.mime)?;
                Some((host, section.mime.clone(), Some(section.clone()), section.file.clone()))
            }
            ScriptTarget::File(path) => {
                let mime = self.script_type_of_file(path)?.to_string();
                Some((self.scripts.host(&mime)?, mime, None, Some(path.clone())))
            }
        }
    }

    /// Ask the host of the code what can be typed at `offset` of `text`
    /// (the editor's whole text). None: the target has no host, or the
    /// host has nothing.
    pub fn script_complete(&mut self, target: &ScriptTarget, text: &str, offset: usize, trigger: Option<char>) -> Option<ScriptCompletions> {
        let (host, mime, section, file) = self.query_parts(target)?;
        let q = ScriptQuery { mime: &mime, section: section.as_deref(), file: file.as_deref(), text, offset: floor_char(text, offset), trigger };
        let mut list = host.complete(self, &q)?;
        list.start = floor_char(text, list.start.min(q.offset));
        Some(list)
    }

    /// Ask the host of the code for the doc of the thing at `offset`.
    pub fn script_hover(&mut self, target: &ScriptTarget, text: &str, offset: usize) -> Option<ScriptHover> {
        let (host, mime, section, file) = self.query_parts(target)?;
        let q = ScriptQuery { mime: &mime, section: section.as_deref(), file: file.as_deref(), text, offset: floor_char(text, offset), trigger: None };
        let mut h = host.hover(self, &q)?;
        (h.start, h.end) = (floor_char(text, h.start), floor_char(text, h.end.max(h.start)));
        Some(h)
    }

    /// Ask the host of the code for the signature of the call at `offset`.
    pub fn script_signature(&mut self, target: &ScriptTarget, text: &str, offset: usize, trigger: Option<char>) -> Option<ScriptSignature> {
        let (host, mime, section, file) = self.query_parts(target)?;
        let q = ScriptQuery { mime: &mime, section: section.as_deref(), file: file.as_deref(), text, offset: floor_char(text, offset), trigger };
        host.signature(self, &q)
    }
}

/// `at`, moved back to the start of its character (and into the text).
fn floor_char(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}
