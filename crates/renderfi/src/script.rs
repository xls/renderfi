//! Script sections and script hosts.
//!
//! ```html
//! <component name="counter" props="count:int=0">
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
//! Without script sections all of this costs nothing: every hook starts
//! with a check of an empty list.

use crate::input::Action;
use crate::{Diagnostic, NodeId, Ui};
use rf_core::TypeId;
use rf_markup::{Pos, ScriptBlock};
use std::sync::Arc;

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
}

struct Entry {
    section: Arc<ScriptSection>,
    /// The host has it loaded.
    running: bool,
    /// The problems of the last load or reload, and what the host
    /// reported since.
    diags: Vec<ScriptDiagnostic>,
}

/// The most diagnostics kept per section.
const MAX_DIAGNOSTICS: usize = 64;

#[derive(Default)]
pub(crate) struct Scripts {
    /// One entry per MIME type.
    hosts: Vec<(String, Arc<dyn ScriptHost>)>,
    entries: Vec<Entry>,
    next: u64,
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

    fn index(&self, id: ScriptId) -> Option<usize> {
        self.entries.iter().position(|e| e.section.id == id)
    }

    fn host(&self, mime: &str) -> Option<Arc<dyn ScriptHost>> {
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
                out.extend(entries.iter().filter(|e| e.running && e.section.component == Some(ty)).map(|e| (e.section.id, host)));
            }
            n = host;
        }
        // the documents above it
        if entries.iter().any(|e| e.section.component.is_none()) {
            let mut cur = Some(node);
            while let Some(c) = cur {
                out.extend(entries.iter().filter(|e| e.running && e.section.component.is_none() && e.section.root == c).map(|e| (e.section.id, NodeId::default())));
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
            if self.call_script(id, &ScriptCall { name: &a.name, instance, action: a }) {
                return true;
            }
        }
        false
    }

    fn call_script(&mut self, id: ScriptId, call: &ScriptCall) -> bool {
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
                fail(if is_javascript(&mime) {
                    format!("<script> holds JavaScript ('{mime}') and no script host is registered for it; renderfi runs no JavaScript itself. To port a web page: move the logic to app code and send it actions with on-* attributes, or write it for a script host that is registered (<script type=\"text/angelscript\">), or register a JavaScript host for '{mime}' (Ui::register_script_host, rfRegisterScriptHost in C). Now {known}")
                } else {
                    format!("<script type=\"{mime}\">: no script host is registered for '{mime}'. Register one before the markup is loaded (Ui::register_script_host in Rust, rfRegisterScriptHost in C; docs/guide/scripting.md), or remove the <script>. Now {known}")
                });
                continue;
            }
            let Some(src) = &b.src else {
                out.push(Pending { mime, source: b.text, file: file.map(str::to_string), pos: b.pos, external: false });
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
                Some(bytes) => out.push(Pending { mime, source: String::from_utf8_lossy(&bytes).into_owned(), file: Some(path), pos: Pos { line: 1, col: 1 }, external: true }),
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
            let section = Arc::new(ScriptSection { id, mime: p.mime, source: p.source, file: p.file, pos: p.pos, external: p.external, component, root: before.map_or(document.unwrap_or_default(), |o| o.root), document, index: i as u32 });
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
                    let running = e.running;
                    if !running || o.source != e.section.source {
                        self.load_script(id, running.then(|| o.source.clone()));
                    }
                }
                None => {
                    st.fresh.push(id);
                    self.scripts.entries.push(Entry { section, running: false, diags: Vec::new() });
                    self.load_script(id, None);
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
        if root.is_null() {
            return;
        }
        for id in st.ids {
            if let Some(i) = self.scripts.index(id) {
                Arc::make_mut(&mut self.scripts.entries[i].section).root = root;
                self.scripts.ready.push(id);
            }
        }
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
    fn load_script(&mut self, id: ScriptId, old_source: Option<String>) -> bool {
        let Some(i) = self.scripts.index(id) else { return false };
        let section = self.scripts.entries[i].section.clone();
        let Some(host) = self.scripts.host(&section.mime) else { return false };
        self.scripts.entries[i].diags.clear();
        let result = match &old_source {
            Some(old) => host.reload(self, &section, old),
            None => host.load(self, &section),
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
