//! [`Lsp`]: the language servers of an app and the editors they serve.
//!
//! The app gives it the editors' events ([`Lsp::handle`]) and calls
//! [`Lsp::update`] after each frame (or when the wake callback ran). The
//! answers go straight into the editors through the `code::` API; what
//! only the app can do (open another file, show a list, a message) comes
//! back from [`Lsp::take_events`].

use crate::config::{Config, ServerConfig};
use crate::protocol::{self as p, Encoding, Location, obj};
use crate::server::{Asked, Goto, Req, Server, State, Sync as SyncKind};
use crate::transport::{Inbox, InboxReader, Incoming, Wake};
use renderfi::{NodeId, Ui};
use rf_util::{FastMap, Json};
use rf_widgets::code::{self, ChangeEvent, CodeEvent, Completions, Doc};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use renderfi::time::Instant;

/// How bad a server's message is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Info,
    Log,
}

/// What the app has to do or show.
#[derive(Clone, Debug, PartialEq)]
pub enum LspEvent {
    /// Show this place: the file is open in another editor (switch to it
    /// and call [`Lsp::reveal`]) or not open (load it, give it to
    /// [`Lsp::open`], then reveal).
    Show(Location),
    /// Several places: references, or more than one definition.
    Locations { title: String, list: Vec<Location> },
    /// `prepare_rename` found a name: ask the user for the new one
    /// (`placeholder` is the current name) and call [`Lsp::rename`].
    RenameReady { node: NodeId, offset: usize, placeholder: String },
    /// Code actions for the selection: show the titles; apply one with
    /// [`Lsp::apply_code_action`].
    CodeActions { node: NodeId, titles: Vec<String> },
    /// A message for the user (from the server or about it).
    Message { level: Level, text: String },
    /// A rename or code action changed `files` open files; the files in
    /// `not_open` would change too but are not open in an editor.
    Edited { files: usize, not_open: Vec<PathBuf> },
    /// A server's state or progress changed (redraw the status area).
    Status,
}

/// One server in the status area.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerStatus {
    pub name: String,
    pub state: State,
    /// Work in progress ("indexing 40%"), or why it failed.
    pub detail: String,
    /// Open documents it serves.
    pub documents: usize,
}

/// The completion list last shown in an editor.
struct Shown {
    line: usize,
    start: usize,
    /// The word follows `.`, `:` or `>` (a member list, not names in scope).
    member: bool,
    list: p::CompletionList,
}

/// An editor whose file a server knows.
struct DocState {
    node: NodeId,
    path: PathBuf,
    uri: String,
    language: String,
    server: usize,
    /// `didOpen` was sent to the server's current process.
    opened: bool,
    /// The version of the last `didOpen`/`didChange`.
    version: i64,
    /// Changes not sent yet (incremental), or `full`: send the whole text.
    changes: Vec<Json>,
    full: bool,
    /// When to ask again for semantic tokens and inlay hints.
    refresh_at: Option<Instant>,
    /// The last semantic tokens: their result id and data (for deltas).
    semantic: Option<(Option<String>, Vec<u32>)>,
    completion: Option<Shown>,
    /// The server's diagnostics as given (for code action requests).
    diagnostics: Json,
}

/// The language servers of an app (see the module docs).
pub struct Lsp {
    config: Config,
    folders: Vec<PathBuf>,
    servers: Vec<Server>,
    docs: Vec<DocState>,
    inbox: Inbox,
    rx: InboxReader,
    wake: Wake,
    events: Vec<LspEvent>,
    /// Program lookups on PATH, by command.
    found: FastMap<String, Option<PathBuf>>,
    /// Problem counts of files that are not open (from publishDiagnostics).
    problems: FastMap<PathBuf, usize>,
    code_actions: Vec<(usize, Json)>,
    next_key: u32,
    /// Completion items replace the rest of the word (LSP "replace"
    /// ranges) instead of inserting before it. Off by default, as in most
    /// editors.
    pub replace_word: bool,
    /// How long after the last change semantic tokens and inlay hints
    /// are asked for again.
    pub refresh_delay: Duration,
    /// The first wait before a crashed server starts again (it doubles
    /// with each crash in a row, up to 30 s).
    pub restart_delay: Duration,
}

impl Lsp {
    /// A client with this configuration and no servers running yet. A
    /// server starts when the first file of its language opens.
    pub fn new(config: Config) -> Lsp {
        let (inbox, rx) = std::sync::mpsc::channel();
        Lsp {
            config,
            folders: Vec::new(),
            servers: Vec::new(),
            docs: Vec::new(),
            inbox,
            rx,
            wake: Arc::new(Mutex::new(None)),
            events: Vec::new(),
            found: FastMap::default(),
            problems: FastMap::default(),
            code_actions: Vec::new(),
            next_key: 1,
            replace_word: false,
            refresh_delay: Duration::from_millis(150),
            restart_delay: Duration::from_millis(500),
        }
    }

    /// Called on a worker thread when a server sent something: wake the
    /// event loop (`rf_platform::Waker::wake`), then call [`Lsp::update`].
    pub fn set_wake_callback(&mut self, f: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut w) = self.wake.lock() {
            *w = Some(Arc::new(f));
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Use another configuration for servers started from now on.
    pub fn set_config(&mut self, config: Config) {
        self.config = config;
        self.found.clear();
    }

    /// Add a workspace folder (the first one is the root servers start
    /// in). Running servers are told when they support it.
    pub fn add_folder(&mut self, folder: &Path) {
        let folder = absolute(folder);
        if self.folders.contains(&folder) {
            return;
        }
        let entry = obj! { "uri" => rf_util::uri::path_to_file_uri(&folder), "name" => folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() };
        for s in self.servers.iter_mut().filter(|s| s.is_ready() && s.caps.folders_notify) {
            s.notify("workspace/didChangeWorkspaceFolders", obj! { "event" => obj! { "added" => Json::Arr(vec![entry.clone()]), "removed" => Json::Arr(vec![]) } });
        }
        self.folders.push(folder);
    }

    pub fn folders(&self) -> &[PathBuf] {
        &self.folders
    }

    // ---- documents ---------------------------------------------------------------

    /// Give the file of editor `node` to its language's server (started
    /// now if needed). `path` is the file on disk (made absolute). False:
    /// no server takes this language (or its program is not found).
    pub fn open(&mut self, ui: &mut Ui, node: NodeId, path: &Path) -> bool {
        self.close(node);
        let path = absolute(path);
        let Some(language) = self.config.language_of(&path) else { return false };
        let Some(si) = self.server_for(&language) else { return false };
        if self.servers[si].state == State::Failed {
            return false;
        }
        self.docs.push(DocState {
            node,
            uri: rf_util::uri::path_to_file_uri(&path),
            path,
            language,
            server: si,
            opened: false,
            version: 0,
            changes: Vec::new(),
            full: false,
            refresh_at: None,
            semantic: None,
            completion: None,
            diagnostics: Json::Null,
        });
        if self.servers[si].is_ready() {
            let di = self.docs.len() - 1;
            self.did_open(ui, di);
        }
        true
    }

    /// The editor is closing its file (or going away).
    pub fn close(&mut self, node: NodeId) {
        let Some(di) = self.doc_index(node) else { return };
        let d = self.docs.remove(di);
        let s = &mut self.servers[d.server];
        s.cancel_where(|r| r.node() == Some(node));
        if d.opened && s.caps.open_close {
            s.notify("textDocument/didClose", obj! { "textDocument" => obj! { "uri" => d.uri } });
        }
    }

    /// True when a server takes care of this editor.
    pub fn serves(&self, node: NodeId) -> bool {
        self.doc_index(node).is_some()
    }

    /// The editor that shows `path`, if any.
    pub fn node_of(&self, path: &Path) -> Option<NodeId> {
        let path = absolute(path);
        self.docs.iter().find(|d| d.path == path).map(|d| d.node)
    }

    fn doc_index(&self, node: NodeId) -> Option<usize> {
        self.docs.iter().position(|d| d.node == node)
    }

    /// The document of a path from a server (which may name the file
    /// another way: through a link, or not canonical).
    fn doc_of_path(&self, path: &Path) -> Option<usize> {
        self.docs.iter().position(|d| d.path == path).or_else(|| {
            let real = absolute(path);
            self.docs.iter().position(|d| d.path == real)
        })
    }

    /// The running server for a language, started if needed.
    fn server_for(&mut self, language: &str) -> Option<usize> {
        let found = &mut self.found;
        let cfg = self.config.server_for(language, |s| found.entry(s.command.clone()).or_insert_with(|| s.program()).is_some())?.clone();
        if let Some(i) = self.servers.iter().position(|s| s.config.name == cfg.name) {
            if self.servers[i].state == State::Stopped {
                self.servers[i].start(&self.folders, &self.inbox, &self.wake);
                self.started(i);
            }
            return Some(i);
        }
        let program = self.found.get(&cfg.command).cloned().flatten()?;
        Some(self.start_server(cfg, program))
    }

    fn start_server(&mut self, cfg: ServerConfig, program: PathBuf) -> usize {
        let mut s = Server::new(cfg, program, self.next_key);
        self.next_key += 1;
        s.backoff = self.restart_delay;
        s.start(&self.folders, &self.inbox, &self.wake);
        self.servers.push(s);
        let i = self.servers.len() - 1;
        self.started(i);
        i
    }

    fn started(&mut self, si: usize) {
        if self.servers[si].state == State::Failed {
            let text = self.servers[si].error.clone();
            self.events.push(LspEvent::Message { level: Level::Error, text });
        }
        self.events.push(LspEvent::Status);
    }

    fn did_open(&mut self, ui: &mut Ui, di: usize) {
        let Some(text) = code::text(ui, self.docs[di].node) else { return };
        let d = &mut self.docs[di];
        d.opened = true;
        d.version = 1;
        d.changes.clear();
        d.full = false;
        d.semantic = None;
        d.refresh_at = Some(Instant::now());
        let s = &mut self.servers[d.server];
        s.notify("textDocument/didOpen", obj! { "textDocument" => obj! { "uri" => d.uri.as_str(), "languageId" => d.language.as_str(), "version" => d.version, "text" => text } });
    }

    // ---- editor events -------------------------------------------------------------

    /// Give an event of editor `node` (from `code::take_events`) to its
    /// server. Changes and saves are sent; completion, hover, signature
    /// and definition requests go to the server, and true says the
    /// server took the request (false: answer it some other way).
    pub fn handle(&mut self, ui: &mut Ui, node: NodeId, event: &CodeEvent) -> bool {
        let Some(di) = self.doc_index(node) else { return false };
        match event {
            CodeEvent::Change(c) => {
                self.changed(di, Some(c));
                self.requery_completion(ui, di);
                false
            }
            CodeEvent::Resync => {
                self.changed(di, None);
                false
            }
            CodeEvent::Save => {
                self.flush(ui, di);
                let d = &self.docs[di];
                let s = &mut self.servers[d.server];
                if d.opened && s.caps.save {
                    let text = if s.caps.save_text { code::text(ui, node).map_or(Json::Null, Json::Str) } else { Json::Null };
                    let mut params = obj! { "textDocument" => obj! { "uri" => d.uri.as_str() } };
                    if !text.is_null() {
                        params.set("text", text);
                    }
                    s.notify("textDocument/didSave", params);
                }
                false
            }
            CodeEvent::Completion { offset, trigger } => self.completion(ui, di, *offset, *trigger),
            CodeEvent::CompletionAccepted { index } => self.accepted(ui, di, *index),
            CodeEvent::Hover { offset } => self.hover(ui, di, *offset),
            CodeEvent::Signature { offset, trigger } => self.signature(ui, di, *offset, *trigger),
            CodeEvent::Definition { offset } => self.goto(ui, node, *offset, Goto::Definition),
            _ => false,
        }
    }

    /// Note a change for the next `didChange` (None: send the whole text).
    fn changed(&mut self, di: usize, c: Option<&ChangeEvent>) {
        let d = &mut self.docs[di];
        if !d.opened {
            return;
        }
        let s = &mut self.servers[d.server];
        match (s.caps.sync, c) {
            (SyncKind::None, _) => return,
            (SyncKind::Incremental, Some(c)) if !d.full => {
                let (a, b) = match s.encoding {
                    Encoding::Utf8 => (c.start.col, c.end.col),
                    Encoding::Utf16 => (c.start_utf16, c.end_utf16),
                };
                d.changes.push(obj! { "range" => p::lsp_range((c.start.line, a), (c.end.line, b)), "text" => c.text.as_str() });
            }
            _ => {
                d.full = true;
                d.changes.clear();
            }
        }
        let node = d.node;
        s.cancel_where(|r| r.node() == Some(node) && r.stale_after_edit());
    }

    /// Send the changes noted for a document as one `didChange`.
    fn flush(&mut self, ui: &mut Ui, di: usize) {
        let d = &mut self.docs[di];
        if !d.opened || (d.changes.is_empty() && !d.full) {
            return;
        }
        let changes = if d.full {
            let Some(text) = code::text(ui, d.node) else { return };
            vec![obj! { "text" => text }]
        } else {
            std::mem::take(&mut d.changes)
        };
        d.full = false;
        d.version += 1;
        d.refresh_at = Some(Instant::now() + self.refresh_delay);
        let params = obj! { "textDocument" => obj! { "uri" => d.uri.as_str(), "version" => d.version }, "contentChanges" => Json::Arr(changes) };
        self.servers[d.server].notify("textDocument/didChange", params);
    }

    /// The document of `di` if its server is ready for requests: flushes
    /// its changes first, so the server sees the text the editor has.
    fn ready(&mut self, ui: &mut Ui, di: usize) -> Option<usize> {
        let si = self.docs[di].server;
        if !self.servers[si].is_ready() || !self.docs[di].opened {
            return None;
        }
        self.flush(ui, di);
        Some(si)
    }

    /// A position request's params: the document and the place of `offset`.
    fn place(&self, ui: &mut Ui, di: usize, offset: usize) -> Option<Json> {
        let enc = self.servers[self.docs[di].server].encoding;
        let pos = code::with_doc(ui, self.docs[di].node, |d| p::from_offset(d, enc, offset))?;
        Some(obj! { "textDocument" => obj! { "uri" => self.docs[di].uri.as_str() }, "position" => pos })
    }

    // ---- completion -----------------------------------------------------------------

    fn completion(&mut self, ui: &mut Ui, di: usize, offset: usize, trigger: Option<char>) -> bool {
        let Some(si) = self.ready(ui, di) else { return false };
        if !self.servers[si].caps.completion {
            return false;
        }
        let node = self.docs[di].node;
        let Some((line, word_start, member)) = code::with_doc(ui, node, |d| {
            let pos = d.pos(offset);
            let start = word_start(d, offset);
            (pos.line, start, is_member(d, start))
        }) else {
            return false;
        };
        // Something shows at once; the server's answer replaces it: the
        // list shown last at this word, or else (for a new word that is
        // not a member) the last list of names, without its ranges.
        let mut shown_cache = false;
        if let Some(c) = &self.docs[di].completion {
            let interim = if c.line == line && c.start == word_start {
                Some(Completions { items: c.list.items.clone(), start: c.list.start, end: None })
            } else if !member && !c.member && trigger.is_none() {
                let items = c.list.items.iter().map(|i| code::CompletionItem { replace_start: None, replace_after: 0, ..i.clone() }).collect();
                Some(Completions { items, start: word_start, end: None })
            } else {
                None
            };
            if let Some(list) = interim {
                code::set_completions(ui, node, Some(list));
                shown_cache = true;
            }
        }
        self.request_completion(ui, di, offset, trigger, Asked { node, word_start, line, shown_cache });
        true
    }

    fn request_completion(&mut self, ui: &mut Ui, di: usize, offset: usize, trigger: Option<char>, asked: Asked) {
        let node = self.docs[di].node;
        let Some(mut params) = self.place(ui, di, offset) else { return };
        let context = match trigger {
            Some(c) => obj! { "triggerKind" => 2i64, "triggerCharacter" => c.to_string() },
            None => obj! { "triggerKind" => 1i64 },
        };
        params.set("context", context);
        let s = &mut self.servers[self.docs[di].server];
        let req = Req::Completion(asked);
        s.cancel_where(|r| r.node() == Some(node) && r.same_kind(&req));
        s.request("textDocument/completion", params, req);
    }

    /// The word grew while an incomplete list is open: ask again.
    fn requery_completion(&mut self, ui: &mut Ui, di: usize) {
        let node = self.docs[di].node;
        let Some(c) = &self.docs[di].completion else { return };
        if !c.list.incomplete || !code::completion_open(ui, node) {
            return;
        }
        let (line, start) = (c.line, c.start);
        let head = code::selections(ui, node).first().map_or(0, |s| s.1);
        if self.ready(ui, di).is_some() {
            self.request_completion(ui, di, head, None, Asked { node, word_start: start, line, shown_cache: true });
        }
    }

    fn completion_answer(&mut self, ui: &mut Ui, si: usize, asked: Asked, result: &Json) {
        let Asked { node, word_start, line, shown_cache } = asked;
        let Some(di) = self.doc_index(node) else { return };
        let enc = self.servers[si].encoding;
        let replace = self.replace_word;
        // still in the same word? (the user may have typed on, or left)
        let list = code::with_doc(ui, node, |d| {
            let head = d.primary_sel().head;
            if head < word_start || d.pos(head).line != line || d.slice(word_start, head).chars().any(|c| !is_word(c)) {
                return None;
            }
            Some((p::completion_list(result, d, enc, head, word_start, replace), is_member(d, word_start)))
        })
        .flatten();
        let Some((list, member)) = list else { return };
        // a cached list was shown and closed since (an item went in, or
        // Escape): do not open it again
        if shown_cache && !code::completion_open(ui, node) {
            self.docs[di].completion = Some(Shown { line, start: word_start, member, list });
            return;
        }
        code::set_completions(ui, node, Some(Completions { items: list.items.clone(), start: list.start, end: None }));
        self.docs[di].completion = Some(Shown { line, start: word_start, member, list });
    }

    /// An item went in: add its extra edits (imports), asking the server
    /// for them first when it fills items in later.
    fn accepted(&mut self, ui: &mut Ui, di: usize, index: usize) -> bool {
        let Some(raw) = self.docs[di].completion.as_ref().and_then(|c| c.list.raw.get(index)).cloned() else { return false };
        let si = self.docs[di].server;
        if !raw.get("additionalTextEdits").is_null() || !self.servers[si].caps.completion_resolve {
            self.item_edits(ui, di, &raw);
            return true;
        }
        if self.ready(ui, di).is_none() {
            return false;
        }
        let node = self.docs[di].node;
        self.servers[si].request("completionItem/resolve", raw, Req::Resolve { node, index });
        true
    }

    fn item_edits(&mut self, ui: &mut Ui, di: usize, item: &Json) {
        let (node, si) = (self.docs[di].node, self.docs[di].server);
        let enc = self.servers[si].encoding;
        let extra = item.get("additionalTextEdits");
        if !extra.items().is_empty()
            && let Some(edits) = code::with_doc(ui, node, |d| p::text_edits(extra, d, enc))
        {
            code::apply_edits(ui, node, edits);
        }
        let cmd = item.get("command");
        if !cmd.is_null() {
            self.execute(si, cmd);
        }
    }

    fn execute(&mut self, si: usize, cmd: &Json) {
        let params = obj! { "command" => cmd.get("command").clone(), "arguments" => cmd.get("arguments").clone() };
        self.servers[si].request("workspace/executeCommand", params, Req::Command);
    }

    // ---- hover, signature help, locations --------------------------------------------

    fn hover(&mut self, ui: &mut Ui, di: usize, offset: usize) -> bool {
        let Some(si) = self.ready(ui, di) else { return false };
        if !self.servers[si].caps.hover {
            return false;
        }
        let node = self.docs[di].node;
        let Some(params) = self.place(ui, di, offset) else { return false };
        let version = code::with_doc(ui, node, |d| d.version).unwrap_or(0);
        let req = Req::Hover { node, offset, version };
        let s = &mut self.servers[si];
        s.cancel_where(|r| r.node() == Some(node) && r.same_kind(&req));
        s.request("textDocument/hover", params, req);
        true
    }

    fn signature(&mut self, ui: &mut Ui, di: usize, offset: usize, trigger: Option<char>) -> bool {
        let Some(si) = self.ready(ui, di) else { return false };
        if !self.servers[si].caps.signature {
            return false;
        }
        let node = self.docs[di].node;
        let Some(mut params) = self.place(ui, di, offset) else { return false };
        params.set("context", obj! { "triggerKind" => if trigger.is_some() { 2i64 } else { 1 }, "triggerCharacter" => trigger.map(|c| c.to_string()), "isRetrigger" => false });
        let version = code::with_doc(ui, node, |d| d.version).unwrap_or(0);
        let req = Req::Signature { node, version };
        let s = &mut self.servers[si];
        s.cancel_where(|r| r.node() == Some(node) && r.same_kind(&req));
        s.request("textDocument/signatureHelp", params, req);
        true
    }

    /// Ask where the thing at `offset` is defined (or declared, its type,
    /// its references). The answer moves the caret, or comes back as
    /// [`LspEvent::Show`] or [`LspEvent::Locations`].
    pub fn goto(&mut self, ui: &mut Ui, node: NodeId, offset: usize, what: Goto) -> bool {
        let Some(di) = self.doc_index(node) else { return false };
        let Some(si) = self.ready(ui, di) else { return false };
        let caps = &self.servers[si].caps;
        let can = match what {
            Goto::Definition => caps.definition,
            Goto::Declaration => caps.declaration,
            Goto::TypeDefinition => caps.type_definition,
            Goto::References => caps.references,
        };
        if !can {
            return false;
        }
        let Some(mut params) = self.place(ui, di, offset) else { return false };
        if what == Goto::References {
            params.set("context", obj! { "includeDeclaration" => true });
        }
        let req = Req::Goto { node, what };
        let s = &mut self.servers[si];
        s.cancel_where(|r| r.node() == Some(node) && r.same_kind(&req));
        s.request(what.method(), params, req);
        true
    }

    fn goto_answer(&mut self, ui: &mut Ui, si: usize, node: NodeId, what: Goto, result: &Json) {
        let list = p::locations(result, self.servers[si].encoding);
        let Some(first) = list.first().cloned() else {
            self.events.push(LspEvent::Message { level: Level::Info, text: format!("no {} found", what.name()) });
            return;
        };
        if what == Goto::References || list.len() > 1 {
            let title = format!("{} {}", list.len(), what.name());
            self.events.push(LspEvent::Locations { title, list });
            if what == Goto::References {
                return;
            }
        }
        match self.doc_index(node) {
            Some(di) if self.docs[di].path == first.path => self.reveal(ui, node, &first),
            _ => self.events.push(LspEvent::Show(first)),
        }
    }

    /// Select a location in editor `node` (which shows its file) and
    /// scroll to it.
    pub fn reveal(&mut self, ui: &mut Ui, node: NodeId, at: &Location) {
        if let Some((a, b)) = code::with_doc(ui, node, |d| at.range_in(d)) {
            code::set_selections(ui, node, &[(a, b)]);
        }
    }

    // ---- formatting, rename, code actions ------------------------------------------------

    /// Format the selection (when there is one and the server can) or the
    /// whole file. The edits go in as one undo step.
    pub fn format(&mut self, ui: &mut Ui, node: NodeId) -> bool {
        let sel = code::selections(ui, node).first().copied().unwrap_or_default();
        let (a, b) = (sel.0.min(sel.1), sel.0.max(sel.1));
        self.format_range(ui, node, (a != b).then_some((a, b)))
    }

    /// Format a byte range (None: the whole file).
    pub fn format_range(&mut self, ui: &mut Ui, node: NodeId, range: Option<(usize, usize)>) -> bool {
        let Some(di) = self.doc_index(node) else { return false };
        let Some(si) = self.ready(ui, di) else { return false };
        let caps = &self.servers[si].caps;
        let range = range.filter(|_| caps.range_format);
        if range.is_none() && !caps.format {
            return false;
        }
        let enc = self.servers[si].encoding;
        let Some((version, tab, spaces, r)) = code::with_doc(ui, node, |d| (d.version, d.tab_size, !d.use_tabs, range.map(|(a, b)| p::range_of(d, enc, a, b)))) else { return false };
        let mut params = obj! { "textDocument" => obj! { "uri" => self.docs[di].uri.as_str() }, "options" => obj! { "tabSize" => tab, "insertSpaces" => spaces, "trimTrailingWhitespace" => true } };
        let method = match r {
            Some(r) => {
                params.set("range", r);
                "textDocument/rangeFormatting"
            }
            None => "textDocument/formatting",
        };
        self.servers[si].request(method, params, Req::Format { node, version });
        true
    }

    /// Check that the thing at `offset` can be renamed; the answer comes
    /// as [`LspEvent::RenameReady`] (or a message). Servers that cannot
    /// check answer at once with the word at `offset`.
    pub fn prepare_rename(&mut self, ui: &mut Ui, node: NodeId, offset: usize) -> bool {
        let Some(di) = self.doc_index(node) else { return false };
        let Some(si) = self.ready(ui, di) else { return false };
        if !self.servers[si].caps.rename {
            return false;
        }
        if !self.servers[si].caps.prepare_rename {
            let word = code::with_doc(ui, node, |d| {
                let (a, b) = d.word_at(offset);
                d.slice(a, b)
            });
            self.events.push(LspEvent::RenameReady { node, offset, placeholder: word.unwrap_or_default() });
            return true;
        }
        let Some(params) = self.place(ui, di, offset) else { return false };
        self.servers[si].request("textDocument/prepareRename", params, Req::PrepareRename { node, offset });
        true
    }

    /// Rename the thing at `offset` everywhere: the edits go into every
    /// open file they touch (one undo step in each).
    pub fn rename(&mut self, ui: &mut Ui, node: NodeId, offset: usize, new_name: &str) -> bool {
        let Some(di) = self.doc_index(node) else { return false };
        let Some(si) = self.ready(ui, di) else { return false };
        if !self.servers[si].caps.rename {
            return false;
        }
        // other open files of this server must be up to date too
        for k in 0..self.docs.len() {
            if self.docs[k].server == si {
                self.flush(ui, k);
            }
        }
        let Some(mut params) = self.place(ui, di, offset) else { return false };
        params.set("newName", new_name);
        self.servers[si].request("textDocument/rename", params, Req::Rename);
        true
    }

    /// Ask for code actions at the selection (with the diagnostics
    /// there). The titles come as [`LspEvent::CodeActions`].
    pub fn code_actions(&mut self, ui: &mut Ui, node: NodeId) -> bool {
        let Some(di) = self.doc_index(node) else { return false };
        let Some(si) = self.ready(ui, di) else { return false };
        if !self.servers[si].caps.code_action {
            return false;
        }
        let enc = self.servers[si].encoding;
        let sel = code::selections(ui, node).first().copied().unwrap_or_default();
        let Some((range, lines)) = code::with_doc(ui, node, |d| {
            let (a, b) = (sel.0.min(sel.1), sel.0.max(sel.1));
            (p::range_of(d, enc, a, b), (d.pos(a).line, d.pos(b).line))
        }) else {
            return false;
        };
        // the diagnostics on the selected lines
        let diags: Vec<Json> = self.docs[di]
            .diagnostics
            .items()
            .iter()
            .filter(|d| {
                let (s, e) = (p::position(d.get("range").get("start")).0, p::position(d.get("range").get("end")).0);
                s <= lines.1 && e >= lines.0
            })
            .cloned()
            .collect();
        let params = obj! { "textDocument" => obj! { "uri" => self.docs[di].uri.as_str() }, "range" => range, "context" => obj! { "diagnostics" => Json::Arr(diags), "triggerKind" => 1i64 } };
        let req = Req::CodeActions { node };
        let s = &mut self.servers[si];
        s.cancel_where(|r| r.same_kind(&req));
        s.request("textDocument/codeAction", params, req);
        true
    }

    /// Apply code action `index` of the last [`LspEvent::CodeActions`].
    pub fn apply_code_action(&mut self, ui: &mut Ui, index: usize) -> bool {
        let Some((si, action)) = self.code_actions.get(index).cloned() else { return false };
        if !self.servers[si].is_ready() {
            return false;
        }
        // a Command, or a CodeAction with an edit and/or a command
        if action.get("command").as_str().is_some() {
            self.execute(si, &action);
            return true;
        }
        if action.get("edit").is_null() && self.servers[si].caps.code_action_resolve {
            self.servers[si].request("codeAction/resolve", action, Req::ResolveAction);
            return true;
        }
        self.run_action(ui, si, &action);
        true
    }

    fn run_action(&mut self, ui: &mut Ui, si: usize, action: &Json) {
        if !action.get("edit").is_null() {
            self.apply_workspace_edit(ui, si, action.get("edit"));
        }
        if !action.get("command").is_null() {
            self.execute(si, action.get("command"));
        }
    }

    /// Put a `WorkspaceEdit` into the open files it touches.
    fn apply_workspace_edit(&mut self, ui: &mut Ui, si: usize, edit: &Json) -> bool {
        let (files, skipped) = p::workspace_edit(edit);
        let enc = self.servers[si].encoding;
        let mut done = 0;
        let mut not_open = Vec::new();
        for (path, edits) in files {
            match self.doc_of_path(&path) {
                Some(di) => {
                    let node = self.docs[di].node;
                    if let Some(list) = code::with_doc(ui, node, |d| p::text_edits(&edits, d, enc)) {
                        code::apply_edits(ui, node, list);
                        done += 1;
                    }
                }
                None => not_open.push(path),
            }
        }
        if skipped > 0 {
            self.events.push(LspEvent::Message { level: Level::Warning, text: format!("{skipped} file operations (create, rename, delete) were not done") });
        }
        let all = not_open.is_empty() && skipped == 0;
        self.events.push(LspEvent::Edited { files: done, not_open });
        all
    }

    // ---- the status area ------------------------------------------------------------------

    /// Every server and what it does.
    pub fn status(&self) -> Vec<ServerStatus> {
        self.servers
            .iter()
            .enumerate()
            .map(|(i, s)| ServerStatus {
                name: s.config.name.clone(),
                state: s.state,
                detail: match s.state {
                    State::Failed | State::Restarting => s.error.clone(),
                    _ => s.progress.last().map(|p| p.1.clone()).unwrap_or_default(),
                },
                documents: self.docs.iter().filter(|d| d.server == i).count(),
            })
            .collect()
    }

    /// The status of the server of editor `node` in a few words
    /// ("rust-analyzer: indexing 40%"); "" when no server serves it.
    pub fn status_text(&self, node: NodeId) -> String {
        let Some(di) = self.doc_index(node) else { return String::new() };
        let s = &self.servers[self.docs[di].server];
        match (s.state, s.progress.last()) {
            (State::Ready, Some((_, p))) => format!("{}: {p}", s.config.name),
            (State::Ready, None) => s.config.name.clone(),
            (st, _) => format!("{}: {}", s.config.name, st.name()),
        }
    }

    /// Problems the servers reported in files that are not open.
    pub fn problems_elsewhere(&self) -> usize {
        self.problems.values().sum()
    }

    /// The last lines a server wrote to stderr or its log.
    pub fn log(&self, name: &str) -> Vec<String> {
        self.servers.iter().find(|s| s.config.name == name).map(|s| s.log.iter().cloned().collect()).unwrap_or_default()
    }

    /// What the app has to do, oldest first.
    pub fn take_events(&mut self) -> Vec<LspEvent> {
        std::mem::take(&mut self.events)
    }

    /// When [`Lsp::update`] has timed work (a restart, a refresh of
    /// semantic tokens): the event loop should wake by then.
    pub fn timeout(&self) -> Option<Duration> {
        let now = Instant::now();
        let restart = self.servers.iter().filter_map(|s| s.restart_at);
        let refresh = self.docs.iter().filter(|d| d.opened).filter_map(|d| d.refresh_at);
        restart.chain(refresh).min().map(|t| t.saturating_duration_since(now))
    }

    // ---- life --------------------------------------------------------------------------

    /// Stop a server and start it again (its files open again).
    pub fn restart(&mut self, name: &str) {
        let Some(si) = self.servers.iter().position(|s| s.config.name == name) else { return };
        self.servers[si].stop();
        self.servers[si].start(&self.folders, &self.inbox, &self.wake);
        for d in self.docs.iter_mut().filter(|d| d.server == si) {
            d.opened = false;
        }
        self.started(si);
    }

    /// Ask every server to end (`shutdown`, then `exit`). Dropping the
    /// `Lsp` does the same.
    pub fn shutdown(&mut self) {
        for s in &mut self.servers {
            s.stop();
        }
        for d in &mut self.docs {
            d.opened = false;
        }
    }

    /// Kill a server's process, as a crash would (for tests).
    pub fn kill(&mut self, name: &str) {
        if let Some(s) = self.servers.iter_mut().find(|s| s.config.name == name) {
            s.kill();
        }
    }

    /// Take what the servers sent and act on it, send pending changes, and
    /// do timed work. Call it after each frame and when the wake callback
    /// ran. True when something changed.
    pub fn update(&mut self, ui: &mut Ui) -> bool {
        let mut any = false;
        while let Ok((key, generation, msg)) = self.rx.try_recv() {
            let Some(si) = self.servers.iter().position(|s| s.key == key) else { continue };
            if self.servers[si].generation != generation {
                continue;
            }
            any = true;
            match msg {
                Incoming::Message(m) => self.message(ui, si, m),
                Incoming::Stderr(line) => self.servers[si].add_log(line),
                Incoming::Closed(why) => {
                    self.servers[si].crashed(why);
                    for d in self.docs.iter_mut().filter(|d| d.server == si) {
                        d.opened = false;
                    }
                    if self.servers[si].state == State::Failed {
                        let text = format!("{}: {}", self.servers[si].config.name, self.servers[si].error);
                        self.events.push(LspEvent::Message { level: Level::Error, text });
                    }
                    self.events.push(LspEvent::Status);
                }
            }
        }
        let now = Instant::now();
        for si in 0..self.servers.len() {
            if self.servers[si].state == State::Restarting && self.servers[si].restart_at.is_some_and(|t| t <= now) {
                self.servers[si].start(&self.folders, &self.inbox, &self.wake);
                self.started(si);
                any = true;
            }
        }
        for di in 0..self.docs.len() {
            self.flush(ui, di);
            if self.docs[di].refresh_at.is_some_and(|t| t <= now) && self.ready(ui, di).is_some() {
                self.docs[di].refresh_at = None;
                self.refresh(ui, di);
            }
        }
        any
    }

    /// Ask for semantic tokens and inlay hints of a document.
    fn refresh(&mut self, ui: &mut Ui, di: usize) {
        let (node, si) = (self.docs[di].node, self.docs[di].server);
        let Some((version, lines)) = code::with_doc(ui, node, |d| (d.version, d.line_count())) else { return };
        let doc = obj! { "uri" => self.docs[di].uri.as_str() };
        let s = &mut self.servers[si];
        if s.caps.semantic.is_some() {
            let req = Req::Semantic { node, version };
            s.cancel_where(|r| r.node() == Some(node) && r.same_kind(&req));
            match self.docs[di].semantic.as_ref().and_then(|t| t.0.clone()).filter(|_| s.caps.semantic_delta) {
                Some(id) => s.request("textDocument/semanticTokens/full/delta", obj! { "textDocument" => doc.clone(), "previousResultId" => id }, req),
                None => s.request("textDocument/semanticTokens/full", obj! { "textDocument" => doc.clone() }, req),
            };
        }
        if s.caps.inlay {
            let req = Req::Inlay { node, version };
            s.cancel_where(|r| r.node() == Some(node) && r.same_kind(&req));
            s.request("textDocument/inlayHint", obj! { "textDocument" => doc, "range" => p::lsp_range((0, 0), (lines, 0)) }, req);
        }
    }

    // ---- messages from servers -------------------------------------------------------------

    fn message(&mut self, ui: &mut Ui, si: usize, m: Json) {
        let method = m.get("method").as_str().map(str::to_string);
        let id = m.get("id").clone();
        match (method, id.is_null()) {
            // an answer to one of our requests
            (None, false) => {
                let Some(n) = id.as_i64() else { return };
                let Some((req, _sent)) = self.servers[si].pending.remove(&n) else { return };
                let error = m.get("error");
                if !error.is_null() {
                    self.request_failed(si, &req, error);
                    return;
                }
                self.answer(ui, si, req, m.get("result"));
            }
            (Some(method), false) => self.server_request(ui, si, &method, id, m.get("params")),
            (Some(method), true) => self.notification(ui, si, &method, m.get("params")),
            (None, true) => {}
        }
    }

    fn request_failed(&mut self, si: usize, req: &Req, error: &Json) {
        let code = error.get("code").as_i64().unwrap_or(0);
        let text = error.get("message").as_str().unwrap_or("").to_string();
        // cancelled, or the text changed meanwhile: nothing to say
        if (-32802..=-32800).contains(&code) {
            return;
        }
        let s = &mut self.servers[si];
        s.add_log(format!("error {code}: {text}"));
        let what = match req {
            Req::Initialize => {
                s.state = State::Failed;
                s.error = format!("initialize failed: {text}");
                self.events.push(LspEvent::Status);
                Some("initialize")
            }
            Req::Format { .. } => Some("format"),
            Req::PrepareRename { .. } | Req::Rename => Some("rename"),
            Req::Goto { what, .. } => Some(what.name()),
            Req::CodeActions { .. } | Req::ResolveAction | Req::Command => Some("code action"),
            _ => None,
        };
        if let Some(what) = what {
            self.events.push(LspEvent::Message { level: Level::Error, text: format!("{}: {what}: {text}", self.servers[si].config.name) });
        }
    }

    fn answer(&mut self, ui: &mut Ui, si: usize, req: Req, result: &Json) {
        let enc = self.servers[si].encoding;
        let version_of = |ui: &mut Ui, node: NodeId| code::with_doc(ui, node, |d| d.version);
        match req {
            Req::Initialize => self.initialized(ui, si, result),
            Req::Shutdown | Req::Command => {}
            Req::Completion(asked) => self.completion_answer(ui, si, asked, result),
            Req::Resolve { node, index } => {
                if let Some(di) = self.doc_index(node) {
                    if let Some(c) = &mut self.docs[di].completion
                        && let Some(slot) = c.list.raw.get_mut(index)
                    {
                        *slot = result.clone();
                    }
                    self.item_edits(ui, di, result);
                }
            }
            Req::Hover { node, offset, version } => {
                if version_of(ui, node) != Some(version) {
                    return;
                }
                let found = code::with_doc(ui, node, |d| p::hover(result, d, enc).map(|(r, t)| (r.unwrap_or_else(|| d.word_at(offset)), t))).flatten();
                let (range, text) = found.unwrap_or(((offset, offset), String::new()));
                code::set_hover(ui, node, range, &text);
            }
            Req::Signature { node, version } => {
                if version_of(ui, node) == Some(version) {
                    code::set_signature(ui, node, p::signature(result, enc));
                }
            }
            Req::Goto { node, what } => self.goto_answer(ui, si, node, what, result),
            Req::Semantic { node, version } => {
                let Some(di) = self.doc_index(node) else { return };
                if version_of(ui, node) != Some(version) {
                    // the text changed: ask again soon
                    self.docs[di].refresh_at.get_or_insert(Instant::now() + self.refresh_delay);
                    return;
                }
                let id = result.get("resultId").as_str().map(str::to_string);
                let data = match (&mut self.docs[di].semantic, result.get("edits")) {
                    (Some((_, data)), Json::Arr(_)) => {
                        p::apply_token_edits(data, result.get("edits"));
                        std::mem::take(data)
                    }
                    _ => p::token_data(result.get("data")),
                };
                let Some(legend) = self.servers[si].caps.semantic.as_ref() else { return };
                let tokens = code::with_doc(ui, node, |d| p::decode_tokens(&data, legend, d, enc)).unwrap_or_default();
                code::set_semantic_tokens(ui, node, tokens);
                self.docs[di].semantic = Some((id, data));
            }
            Req::Inlay { node, version } => {
                if version_of(ui, node) == Some(version) {
                    let hints = code::with_doc(ui, node, |d| p::inlay_hints(result, d, enc)).unwrap_or_default();
                    code::set_inlay_hints(ui, node, hints);
                }
            }
            Req::Format { node, version } => {
                if version_of(ui, node) != Some(version) {
                    self.events.push(LspEvent::Message { level: Level::Info, text: "the text changed while formatting; format again".into() });
                    return;
                }
                if let Some(edits) = code::with_doc(ui, node, |d| p::text_edits(result, d, enc)) {
                    code::apply_edits(ui, node, edits);
                }
            }
            Req::PrepareRename { node, offset } => {
                if result.is_null() {
                    self.events.push(LspEvent::Message { level: Level::Info, text: "this cannot be renamed".into() });
                    return;
                }
                // a Range, { range, placeholder } or { defaultBehavior }
                let range = if result.get("range").is_null() { result } else { result.get("range") };
                let placeholder = code::with_doc(ui, node, |d| match result.get("placeholder").as_str() {
                    Some(t) => t.to_string(),
                    None if !range.get("start").is_null() => {
                        let (a, b) = p::to_range(d, enc, range);
                        d.slice(a, b)
                    }
                    None => {
                        let (a, b) = d.word_at(offset);
                        d.slice(a, b)
                    }
                });
                self.events.push(LspEvent::RenameReady { node, offset, placeholder: placeholder.unwrap_or_default() });
            }
            Req::Rename => {
                if !result.is_null() {
                    self.apply_workspace_edit(ui, si, result);
                }
            }
            Req::CodeActions { node } => {
                let list: Vec<Json> = result.items().iter().filter(|a| a.get("disabled").is_null()).cloned().collect();
                let titles = list.iter().map(|a| a.get("title").as_str().unwrap_or("").to_string()).collect();
                self.code_actions = list.into_iter().map(|a| (si, a)).collect();
                self.events.push(LspEvent::CodeActions { node, titles });
            }
            Req::ResolveAction => self.run_action(ui, si, result),
        }
    }

    fn initialized(&mut self, ui: &mut Ui, si: usize, result: &Json) {
        let caps = result.get("capabilities");
        let s = &mut self.servers[si];
        s.caps = crate::server::Caps::parse(caps);
        let enc = caps.get("positionEncoding").as_str().or(result.get("offsetEncoding").as_str()).or(caps.get("offsetEncoding").as_str());
        s.encoding = if enc == Some("utf-8") { Encoding::Utf8 } else { Encoding::Utf16 };
        s.state = State::Ready;
        s.notify("initialized", obj! {});
        if !s.config.settings.is_null() {
            let settings = s.config.settings.clone();
            s.notify("workspace/didChangeConfiguration", obj! { "settings" => settings });
        }
        for di in 0..self.docs.len() {
            if self.docs[di].server == si {
                self.did_open(ui, di);
            }
        }
        self.events.push(LspEvent::Status);
    }

    fn server_request(&mut self, ui: &mut Ui, si: usize, method: &str, id: Json, params: &Json) {
        match method {
            "workspace/configuration" => {
                let settings = &self.servers[si].config.settings;
                let answer = params.get("items").items().iter().map(|it| section(settings, it.get("section").as_str().unwrap_or("")).clone()).collect();
                self.servers[si].respond(id, Json::Arr(answer));
            }
            "workspace/applyEdit" => {
                let applied = self.apply_workspace_edit(ui, si, params.get("edit"));
                self.servers[si].respond(id, obj! { "applied" => applied });
            }
            "workspace/workspaceFolders" => {
                let list = self.folders.iter().map(|f| obj! { "uri" => rf_util::uri::path_to_file_uri(f), "name" => f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }).collect();
                self.servers[si].respond(id, Json::Arr(list));
            }
            "workspace/semanticTokens/refresh" | "workspace/inlayHint/refresh" => {
                self.servers[si].respond(id, Json::Null);
                let soon = Instant::now();
                for d in self.docs.iter_mut().filter(|d| d.server == si) {
                    d.refresh_at = Some(soon);
                }
            }
            "window/showMessageRequest" => {
                self.show_message(si, params);
                self.servers[si].respond(id, Json::Null);
            }
            "window/showDocument" => {
                let uri = params.get("uri").as_str().unwrap_or("");
                let ok = match rf_util::uri::file_uri_to_path(uri) {
                    Some(path) => {
                        let r = params.get("selection");
                        let (start, end) = (p::position(r.get("start")), p::position(r.get("end")));
                        self.events.push(LspEvent::Show(Location { path, uri: uri.to_string(), start, end, encoding: self.servers[si].encoding }));
                        true
                    }
                    None => false,
                };
                self.servers[si].respond(id, obj! { "success" => ok });
            }
            "window/workDoneProgress/create" | "client/registerCapability" | "client/unregisterCapability" | "workspace/codeLens/refresh" | "workspace/diagnostic/refresh" => self.servers[si].respond(id, Json::Null),
            _ => self.servers[si].respond_error(id, -32601, "not supported by this client"),
        }
    }

    fn show_message(&mut self, si: usize, params: &Json) {
        let level = match params.get("type").as_i64() {
            Some(1) => Level::Error,
            Some(2) => Level::Warning,
            Some(3) => Level::Info,
            _ => Level::Log,
        };
        let text = format!("{}: {}", self.servers[si].config.name, params.get("message").as_str().unwrap_or(""));
        self.events.push(LspEvent::Message { level, text });
    }

    fn notification(&mut self, ui: &mut Ui, si: usize, method: &str, params: &Json) {
        match method {
            "textDocument/publishDiagnostics" => {
                let Some(path) = params.get("uri").as_str().and_then(rf_util::uri::file_uri_to_path) else { return };
                let list = params.get("diagnostics");
                match self.doc_of_path(&path) {
                    Some(di) => {
                        let node = self.docs[di].node;
                        let enc = self.servers[si].encoding;
                        if let Some(d) = code::with_doc(ui, node, |d| p::diagnostics(list, d, enc)) {
                            code::set_diagnostics(ui, node, d);
                        }
                        self.docs[di].diagnostics = list.clone();
                        self.problems.remove(&path);
                    }
                    None if list.items().is_empty() => {
                        self.problems.remove(&path);
                    }
                    None => {
                        self.problems.insert(path, list.items().len());
                    }
                }
            }
            "$/progress" => {
                let token = match params.get("token") {
                    Json::Str(s) => s.clone(),
                    t => t.to_string(),
                };
                let v = params.get("value");
                let s = &mut self.servers[si];
                match v.get("kind").as_str() {
                    Some("begin") | Some("report") => {
                        let old = s.progress.iter().position(|p| p.0 == token);
                        let title = match old {
                            Some(i) => s.progress[i].1.split(" — ").next().unwrap_or("").to_string(),
                            None => v.get("title").as_str().unwrap_or("").to_string(),
                        };
                        let mut text = title;
                        if let Some(m) = v.get("message").as_str().filter(|m| !m.is_empty()) {
                            text = format!("{text} — {m}");
                        }
                        if let Some(pc) = v.get("percentage").as_u64() {
                            text = format!("{text} {pc}%");
                        }
                        match old {
                            Some(i) => s.progress[i].1 = text,
                            None => s.progress.push((token, text)),
                        }
                    }
                    Some("end") => s.progress.retain(|p| p.0 != token),
                    _ => return,
                }
                self.events.push(LspEvent::Status);
            }
            "window/showMessage" => self.show_message(si, params),
            "window/logMessage" => {
                let line = params.get("message").as_str().unwrap_or("").to_string();
                self.servers[si].add_log(line);
            }
            _ => {}
        }
    }
}

impl Drop for Lsp {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// A letter, digit or `_`: the characters of a word for completion.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The word at `start` follows `.`, `:` or `>` (a member, a path).
fn is_member(d: &Doc, start: usize) -> bool {
    let pos = d.pos(start);
    matches!(d.line(pos.line)[..pos.col].chars().next_back(), Some('.' | ':' | '>'))
}

/// Where the word that ends at `offset` starts (on its line).
fn word_start(d: &Doc, offset: usize) -> usize {
    let pos = d.pos(offset);
    let line = &d.line(pos.line)[..pos.col];
    let start = line.char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(pos.col, |(i, _)| i);
    d.line_start(pos.line) + start
}

/// The part of `settings` at a dotted section (`rust-analyzer.cargo`);
/// the whole value for "".
fn section<'a>(settings: &'a Json, name: &str) -> &'a Json {
    if name.is_empty() {
        return settings;
    }
    name.split('.').fold(settings, |v, k| v.get(k))
}

/// `path` made absolute (and canonical when it exists), as servers see it.
fn absolute(path: &Path) -> PathBuf {
    let p = std::fs::canonicalize(path).unwrap_or_else(|_| std::env::current_dir().map(|d| d.join(path)).unwrap_or_else(|_| path.to_path_buf()));
    // Windows: canonicalize gives `\\?\C:\...`, which servers do not use
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}
