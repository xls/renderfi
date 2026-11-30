//! One language server process as the client sees it: its state, the
//! requests waiting for answers, what it said it can do, and restarts
//! after a crash (with a growing wait between tries).

use crate::config::ServerConfig;
use crate::protocol::{Encoding, Legend, obj};
use crate::transport::{Inbox, Spawn, Transport, Wake};
use renderfi::NodeId;
use rf_util::{FastMap, Json};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;
use renderfi::time::Instant;

/// Where a server is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Started; `initialize` has no answer yet.
    Starting,
    Ready,
    /// It ended without being asked; it starts again at a set time.
    Restarting,
    /// Asked to stop (or stopped).
    Stopped,
    /// It could not start, or crashed too often.
    Failed,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Starting => "starting",
            State::Ready => "ready",
            State::Restarting => "restarting",
            State::Stopped => "stopped",
            State::Failed => "failed",
        }
    }
}

/// What a location request asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goto {
    Definition,
    Declaration,
    TypeDefinition,
    References,
}

impl Goto {
    pub(crate) fn method(self) -> &'static str {
        match self {
            Goto::Definition => "textDocument/definition",
            Goto::Declaration => "textDocument/declaration",
            Goto::TypeDefinition => "textDocument/typeDefinition",
            Goto::References => "textDocument/references",
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Goto::Definition => "definition",
            Goto::Declaration => "declaration",
            Goto::TypeDefinition => "type definition",
            Goto::References => "references",
        }
    }
}

/// A request waiting for its answer, with what the answer is for.
/// `version` is the editor document's version when it was asked: an
/// answer for an older text is dropped where that matters.
#[derive(Clone, Debug)]
pub(crate) enum Req {
    Initialize,
    Shutdown,
    Completion(Asked),
    Resolve { node: NodeId, index: usize },
    Hover { node: NodeId, offset: usize, version: u64 },
    Signature { node: NodeId, version: u64 },
    Goto { node: NodeId, what: Goto },
    Semantic { node: NodeId, version: u64 },
    Inlay { node: NodeId, version: u64 },
    Format { node: NodeId, version: u64 },
    PrepareRename { node: NodeId, offset: usize },
    Rename,
    CodeActions { node: NodeId },
    ResolveAction,
    Command,
}

impl Req {
    /// The editor this request is for (None: not about one document).
    pub fn node(&self) -> Option<NodeId> {
        match *self {
            Req::Completion(Asked { node, .. })
            | Req::Resolve { node, .. }
            | Req::Hover { node, .. }
            | Req::Signature { node, .. }
            | Req::Goto { node, .. }
            | Req::Semantic { node, .. }
            | Req::Inlay { node, .. }
            | Req::Format { node, .. }
            | Req::PrepareRename { node, .. }
            | Req::CodeActions { node } => Some(node),
            _ => None,
        }
    }

    /// The same kind of request (a newer one makes an older one stale).
    pub fn same_kind(&self, other: &Req) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    /// Its answer is worth nothing once the text changed.
    pub fn stale_after_edit(&self) -> bool {
        matches!(self, Req::Hover { .. } | Req::Signature { .. } | Req::Semantic { .. } | Req::Inlay { .. } | Req::CodeActions { .. })
    }
}

/// A completion request: the word it was asked in (`word_start` on
/// `line`), and whether a cached list was shown meanwhile.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Asked {
    pub node: NodeId,
    pub word_start: usize,
    pub line: usize,
    pub shown_cache: bool,
}

/// How the server wants document changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sync {
    None,
    #[default]
    Full,
    Incremental,
}

/// What the server said it can do (from the `initialize` answer).
#[derive(Clone, Debug, Default)]
pub(crate) struct Caps {
    pub sync: Sync,
    pub open_close: bool,
    pub save: bool,
    pub save_text: bool,
    pub completion: bool,
    pub completion_resolve: bool,
    pub hover: bool,
    pub signature: bool,
    pub definition: bool,
    pub declaration: bool,
    pub type_definition: bool,
    pub references: bool,
    pub semantic: Option<Legend>,
    pub semantic_delta: bool,
    pub inlay: bool,
    pub format: bool,
    pub range_format: bool,
    pub rename: bool,
    pub prepare_rename: bool,
    pub code_action: bool,
    pub code_action_resolve: bool,
    pub folders_notify: bool,
}

/// A capability is on when it is `true` or an options object.
fn on(v: &Json) -> bool {
    match v {
        Json::Bool(b) => *b,
        Json::Obj(_) => true,
        _ => false,
    }
}

impl Caps {
    pub fn parse(c: &Json) -> Caps {
        let sync = c.get("textDocumentSync");
        let (kind, open_close, save) = match sync {
            Json::Int(k) => (*k, true, &Json::Null),
            Json::Obj(_) => (sync.get("change").as_i64().unwrap_or(0), sync.get("openClose").as_bool().unwrap_or(false), sync.get("save")),
            _ => (0, false, &Json::Null),
        };
        let semantic = c.get("semanticTokensProvider");
        let full = semantic.get("full");
        Caps {
            sync: match kind {
                1 => Sync::Full,
                2 => Sync::Incremental,
                _ => Sync::None,
            },
            open_close: open_close || matches!(sync, Json::Int(_)),
            save: on(save) || matches!(sync, Json::Int(_)),
            save_text: save.get("includeText").as_bool().unwrap_or(false),
            completion: on(c.get("completionProvider")),
            completion_resolve: c.get("completionProvider").get("resolveProvider").as_bool().unwrap_or(false),
            hover: on(c.get("hoverProvider")),
            signature: on(c.get("signatureHelpProvider")),
            definition: on(c.get("definitionProvider")),
            declaration: on(c.get("declarationProvider")),
            type_definition: on(c.get("typeDefinitionProvider")),
            references: on(c.get("referencesProvider")),
            // only whole-document tokens are asked for
            semantic: on(full).then(|| Legend::new(semantic.get("legend"))),
            semantic_delta: full.get("delta").as_bool().unwrap_or(false),
            inlay: on(c.get("inlayHintProvider")),
            format: on(c.get("documentFormattingProvider")),
            range_format: on(c.get("documentRangeFormattingProvider")),
            rename: on(c.get("renameProvider")),
            prepare_rename: c.get("renameProvider").get("prepareProvider").as_bool().unwrap_or(false),
            code_action: on(c.get("codeActionProvider")),
            code_action_resolve: c.get("codeActionProvider").get("resolveProvider").as_bool().unwrap_or(false),
            folders_notify: {
                let n = c.get("workspace").get("workspaceFolders").get("changeNotifications");
                n.as_bool().unwrap_or(false) || n.as_str().is_some()
            },
        }
    }
}

/// Most lines of the server's log kept.
const LOG_LINES: usize = 200;
/// Crashes in a row before giving up.
const MAX_CRASHES: u32 = 6;
/// A server that ran this long before crashing starts its count over.
const STABLE: Duration = Duration::from_secs(60);

pub(crate) struct Server {
    pub config: ServerConfig,
    pub program: PathBuf,
    pub key: u32,
    /// Grows with every start: messages of an older process are dropped.
    pub generation: u32,
    pub state: State,
    /// Why it failed or restarts.
    pub error: String,
    transport: Option<Transport>,
    next_id: i64,
    pub pending: FastMap<i64, (Req, Instant)>,
    pub caps: Caps,
    pub encoding: Encoding,
    /// Work in progress: (token, text shown).
    pub progress: Vec<(String, String)>,
    crashes: u32,
    started: Instant,
    pub restart_at: Option<Instant>,
    /// First wait before a restart (doubles with each crash, up to 30 s).
    pub backoff: Duration,
    pub log: VecDeque<String>,
}

impl Server {
    pub fn new(config: ServerConfig, program: PathBuf, key: u32) -> Server {
        Server {
            config,
            program,
            key,
            generation: 0,
            state: State::Stopped,
            error: String::new(),
            transport: None,
            next_id: 1,
            pending: FastMap::default(),
            caps: Caps::default(),
            encoding: Encoding::Utf16,
            progress: Vec::new(),
            crashes: 0,
            started: Instant::now(),
            restart_at: None,
            backoff: Duration::from_millis(500),
            log: VecDeque::new(),
        }
    }

    pub fn is_ready(&self) -> bool {
        self.state == State::Ready
    }

    /// Start the process and send `initialize` (the answer comes later).
    pub fn start(&mut self, folders: &[PathBuf], inbox: &Inbox, wake: &Wake) {
        self.generation += 1;
        self.pending.clear();
        self.progress.clear();
        self.restart_at = None;
        let spawn = Spawn { program: &self.program, args: &self.config.args, cwd: folders.first().map(|p| p.as_path()), env: &self.config.env };
        match Transport::spawn(&spawn, self.key, self.generation, inbox.clone(), wake.clone()) {
            Ok(t) => self.transport = Some(t),
            Err(e) => {
                self.state = State::Failed;
                self.error = format!("cannot start {}: {e}", self.program.display());
                return;
            }
        }
        self.state = State::Starting;
        self.started = Instant::now();
        let uri = |p: &PathBuf| rf_util::uri::path_to_file_uri(p);
        let name = |p: &PathBuf| p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());
        let params = obj! {
            "processId" => std::process::id(),
            "clientInfo" => obj! { "name" => "renderfi", "version" => env!("CARGO_PKG_VERSION") },
            "rootUri" => folders.first().map(uri),
            "rootPath" => folders.first().map(|p| p.to_string_lossy().into_owned()),
            "workspaceFolders" => if folders.is_empty() { Json::Null } else { Json::Arr(folders.iter().map(|p| obj! { "uri" => uri(p), "name" => name(p) }).collect()) },
            "capabilities" => crate::protocol::client_capabilities(),
            "initializationOptions" => self.config.options.clone(),
            "trace" => "off",
        };
        self.request("initialize", params, Req::Initialize);
    }

    /// Send a request; returns its id.
    pub fn request(&mut self, method: &str, params: Json, req: Req) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send(obj! { "jsonrpc" => "2.0", "id" => id, "method" => method, "params" => params });
        self.pending.insert(id, (req, Instant::now()));
        id
    }

    pub fn notify(&mut self, method: &str, params: Json) {
        self.send(obj! { "jsonrpc" => "2.0", "method" => method, "params" => params });
    }

    /// Answer a request of the server.
    pub fn respond(&mut self, id: Json, result: Json) {
        self.send(obj! { "jsonrpc" => "2.0", "id" => id, "result" => result });
    }

    pub fn respond_error(&mut self, id: Json, code: i64, message: &str) {
        self.send(obj! { "jsonrpc" => "2.0", "id" => id, "error" => obj! { "code" => code, "message" => message } });
    }

    fn send(&mut self, msg: Json) {
        if let Some(t) = &self.transport {
            t.send(msg);
        }
    }

    /// Cancel requests that `stale` picks (`$/cancelRequest`; their
    /// answers, if any come, are dropped).
    pub fn cancel_where(&mut self, mut stale: impl FnMut(&Req) -> bool) {
        let ids: Vec<i64> = self.pending.iter().filter(|(_, (r, _))| stale(r)).map(|(id, _)| *id).collect();
        for id in ids {
            self.pending.remove(&id);
            self.notify("$/cancelRequest", obj! { "id" => id });
        }
    }

    /// The process ended without being asked: plan a restart.
    pub fn crashed(&mut self, why: String) {
        self.transport = None;
        self.pending.clear();
        self.progress.clear();
        if self.state == State::Stopped {
            return;
        }
        if self.started.elapsed() > STABLE {
            self.crashes = 0;
        }
        self.crashes += 1;
        self.add_log(format!("ended: {why}"));
        if self.crashes > MAX_CRASHES {
            self.state = State::Failed;
            self.error = format!("crashed {} times; last: {why}", self.crashes);
            return;
        }
        let wait = (self.backoff * (1 << (self.crashes - 1).min(10))).min(Duration::from_secs(30));
        self.state = State::Restarting;
        self.error = why;
        self.restart_at = Some(Instant::now() + wait);
    }

    /// Ask the server to end: `shutdown` then `exit` (servers handle
    /// messages in order). A server that does not end is killed later.
    pub fn stop(&mut self) {
        if self.transport.is_some() && matches!(self.state, State::Ready | State::Starting) {
            self.request("shutdown", Json::Null, Req::Shutdown);
            self.notify("exit", Json::Null);
        }
        self.state = State::Stopped;
        self.restart_at = None;
        self.pending.clear();
        self.progress.clear();
        self.transport = None;
    }

    /// Kill the process (for tests of crashes).
    pub fn kill(&mut self) {
        if let Some(t) = &self.transport {
            t.kill();
        }
    }

    pub fn add_log(&mut self, line: String) {
        if self.log.len() >= LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(line);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}
