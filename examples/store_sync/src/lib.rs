//! An issue list that syncs with a server, built on rf-store: the pattern
//! of a web app that keeps a local database fed by REST calls.
//!
//! - The UI only reads the store: the list is a live query shown in a
//!   `<repeat>` ([`rf_store::view::ListView`]), the counters and the status
//!   line are live queries too. Buttons call the sync engine, which writes
//!   the store; the views follow by themselves, a row at a time.
//! - The server is fake (in this process, see [`server`]): slow answers, a
//!   rule that refuses titles with a `!`, an offline switch, and a
//!   teammate who changes issues in the background.
//! - The sync engine ([`sync`]) does optimistic writes with an outbox,
//!   rollback on refusal, retries while offline, and a background refresh
//!   that merges the server's changes.
//!
//! The store is saved in a folder (an append log), so issues and changes
//! made offline are still there after a restart.

pub mod server;
pub mod sync;

use renderfi::{Action, NodeId, Ui, Value, atoms};
use rf_store::view::ListView;
use rf_store::{Filter, Key, LiveQuery, Query, Store};
use rf_widgets::Widgets;
use server::{FakeServer, ServerConfig};
use std::path::PathBuf;
use sync::SyncEngine;

pub const MARKUP: &str = r##"
<box class="app">
  <style>
    .app { flex-direction: column; background-color: var(--rf-bg); color: var(--rf-fg); padding: 16; gap: 10; width: 100%; height: 100% }
    .row { flex-direction: row; align-items: center; gap: 8 }
    .grow { flex-grow: 1 }
    .title { font-size: 18; font-weight: bold }
    .muted { color: var(--rf-muted) }
    .btn { height: 26; padding: 0 12; justify-content: center; border-radius: 4; background-color: var(--rf-button) }
    .btn:hover { background-color: var(--rf-button-hover) }
    .btn.small { height: 22; padding: 0 8 }
    .field { height: 26; padding: 0 8; border-radius: 4; background-color: var(--rf-field); border-width: 1; border-color: var(--rf-line); justify-content: center; cursor: text }
    .field:focus { border-color: var(--rf-accent) }
    .list { flex-direction: column; flex-grow: 1; overflow: scroll; gap: 4 }
    .issue { flex-direction: row; align-items: center; gap: 8; height: 34; padding: 0 10; border-radius: 6; background-color: var(--rf-panel) }
    .issue-title { flex-grow: 1 }
    .badge { padding: 0 6; border-radius: 3; background-color: var(--rf-header); color: var(--rf-muted); font-size: 12 }
    .notice { color: var(--rf-danger) }
  </style>
  <box class="row">
    <text class="title grow">Issues</text>
    <text class="muted" text={stats.text}/>
    <checkbox id="offline" on-change="offline">Offline</checkbox>
    <box class="btn" on-click="refresh"><text>Refresh</text></box>
  </box>
  <box class="row">
    <input id="new" class="field grow" placeholder="A new issue (a title with ! is refused by the server)" on-submit="add"/>
    <input id="search" class="field" style="width: 180" placeholder="Search" on-change="search"/>
  </box>
  <box id="list" class="list">
    <repeat id="rows" each={issues}>
      <box class="issue">
        <checkbox checked={item.done} on-change="toggle"/>
        <text class="issue-title" text={item.title}/>
        <text class="badge" text={item.state}/>
        <box class="btn small" on-click="up"><text>+</text></box>
        <text class="muted" text={item.prio}/>
        <box class="btn small" on-click="delete"><text>Delete</text></box>
      </box>
    </repeat>
  </box>
  <text class="notice" text={meta.sync.notice}/>
  <text class="muted" text={meta.sync.status}/>
</box>"##;

pub const THEME: &str = r#"
:root { --rf-bg: #1d1f23; --rf-panel: #26282d; --rf-header: #2f3238; --rf-line: #3a3d44; --rf-fg: #d8dbe0; --rf-muted: #9aa0aa;
        --rf-accent: #4a8cff; --rf-accent-fg: #ffffff; --rf-button: #383b42; --rf-button-hover: #454953; --rf-field: #1b1d21;
        --rf-danger: #e5534b; --rf-ok: #3fb950 }
"#;

/// The app: the UI, its widgets, the store, the sync engine and the views.
pub struct Issues {
    pub store: Store,
    pub sync: SyncEngine,
    /// What the list shows: the issues that match the search, open first,
    /// then by priority.
    list: LiveQuery,
    view: ListView,
    /// The list's changes once more, for what rows show besides the stored
    /// fields (a done flag, a state badge): only changed rows are set.
    extra: rf_store::Subscription,
    meta_view: ListView,
    open: LiveQuery,
    search: String,
}

/// Where the app keeps its data: `RF_STORE_DIR`, else a folder in the
/// system's temporary folder.
pub fn data_dir() -> PathBuf {
    rf_util::env::text("RF_STORE_DIR").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("renderfi-store-sync"))
}

/// A `Ui` with the widgets, the theme and the app's markup.
pub fn ui() -> Ui {
    let mut ui = Ui::new();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).expect("widgets");
    ui.set_stylesheet("theme", THEME).expect("theme");
    let root = ui.load_markup(MARKUP).expect("markup");
    ui.set_root(root).expect("root");
    ui
}

fn list_query(search: &str) -> Query {
    let mut q = Query::new("issues");
    if !search.trim().is_empty() {
        q = q.filter(Filter::text(&["title"], search));
    }
    q.sort("status").sort_desc("priority").sort("title")
}

impl Issues {
    /// The app on a store saved in `dir` (None: in memory), with a server.
    pub fn new(ui: &mut Ui, dir: Option<PathBuf>, server: FakeServer) -> Issues {
        let mut store = Store::new();
        sync::define(&mut store);
        if let Some(dir) = dir
            && let Err(e) = store.attach(Box::new(rf_store::LogBackend::new(dir)))
        {
            eprintln!("store-sync: the saved data cannot be read ({e}); starting empty");
        }
        let sync = SyncEngine::new(&mut store, server);
        let list = store.live(&list_query("")).expect("the list query");
        let view = ListView::new(ui, &list, "issues");
        let extra = list.subscribe();
        let open = store.live(&Query::new("issues").filter(Filter::eq("status", "open"))).expect("the open query");
        let meta = store.live(&Query::new("meta")).expect("the meta query");
        let meta_view = ListView::new(ui, &meta, "meta");
        let app = Issues { store, sync, list, view, extra, meta_view, open, search: String::new() };
        for r in app.list.rows() {
            app.extra_fields(ui, &r);
        }
        app.counts(ui);
        app
    }

    /// The app with the fake server's default behaviour (latency, teammate).
    pub fn with_server(ui: &mut Ui, dir: Option<PathBuf>, wake: impl Fn() + Send + 'static) -> Issues {
        Issues::new(ui, dir, FakeServer::start(ServerConfig::default(), wake))
    }

    /// What a row shows besides the stored fields: a done flag, a state
    /// badge (sending, refused) and the priority as text.
    fn extra_fields(&self, ui: &mut Ui, r: &rf_store::Record) {
        let (status, pending, error, priority) = (self.field("status"), self.field("pending"), self.field("error"), self.field("priority"));
        let key = rf_store::view::path_key(r.key());
        let state = if r.flag(pending) {
            "sending"
        } else if !r.text(error).is_empty() {
            "refused"
        } else {
            r.text(status)
        };
        set_if(ui, &format!("issues.{key}.done"), Value::Bool(r.text(status) == "done"));
        set_if(ui, &format!("issues.{key}.state"), Value::from(state));
        set_if(ui, &format!("issues.{key}.prio"), Value::from(format!("P{}", r.number(priority) as i64)));
    }

    fn counts(&self, ui: &mut Ui) {
        let text = format!("{} open, {} in all", self.open.len(), self.store.count("issues"));
        set_if(ui, "stats.text", Value::from(text));
    }

    fn field(&self, name: &str) -> rf_store::FieldId {
        self.store.field("issues", name).expect("an issue field")
    }

    /// The key of the issue whose row holds `node`.
    fn issue_of(&self, ui: &Ui, node: NodeId) -> Option<Key> {
        let rows = ui.find("rows")?;
        let mut n = node;
        loop {
            let parent = ui.context().node(n)?.parent?;
            if parent == rows {
                let i = ui.context().node(rows)?.children.iter().position(|&c| c == n)?;
                return self.list.get(i).map(|r| r.key().clone());
            }
            n = parent;
        }
    }

    /// Handle the UI's actions: each one is a call of the sync engine.
    pub fn actions(&mut self, ui: &mut Ui, actions: Vec<Action>) {
        for a in actions {
            match &*a.name {
                "add" => {
                    let title = ui.get(a.node, atoms::TEXT).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                    if !title.trim().is_empty() {
                        self.sync.add(&mut self.store, title.trim(), 2);
                        let _ = ui.set(a.node, atoms::TEXT, "");
                    }
                }
                "search" => {
                    self.search = ui.get(a.node, atoms::TEXT).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                    let _ = self.store.requery(&self.list, &list_query(&self.search));
                }
                "offline" => {
                    let off = rf_widgets::check::checked(ui, a.node);
                    self.sync.server.set_offline(off);
                    if !off {
                        self.sync.refresh_now();
                    }
                }
                "refresh" => self.sync.refresh_now(),
                "toggle" => {
                    if let Some(k) = self.issue_of(ui, a.node) {
                        let done = rf_widgets::check::checked(ui, a.node);
                        self.sync.edit(&mut self.store, &k, &[("status", Value::from(if done { "done" } else { "open" }))]);
                    }
                }
                "up" => {
                    if let Some(k) = self.issue_of(ui, a.node) {
                        let p = self.store.get("issues", &k).map_or(1, |r| r.number(self.field("priority")) as i64);
                        self.sync.edit(&mut self.store, &k, &[("priority", Value::Int(p % 3 + 1))]);
                    }
                }
                "delete" => {
                    if let Some(k) = self.issue_of(ui, a.node) {
                        self.sync.delete(&mut self.store, &k);
                    }
                }
                _ => {}
            }
        }
    }

    /// Once per frame, before the UI updates: answers from the server,
    /// writes of other threads, then the views. Returns true if the UI
    /// changed.
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        self.sync.turn(&mut self.store, ui.now());
        self.store.apply();
        let changed = self.view.sync(ui) | self.meta_view.sync(ui);
        for d in self.extra.take() {
            match d {
                rf_store::Diff::Insert { record, .. } | rf_store::Diff::Update { after: record, .. } => self.extra_fields(ui, &record),
                rf_store::Diff::Reset => {
                    for r in self.list.rows() {
                        self.extra_fields(ui, &r);
                    }
                }
                _ => {}
            }
        }
        if changed {
            self.counts(ui);
        }
        changed
    }

    /// The titles of the list, in order (tests).
    pub fn titles(&self) -> Vec<String> {
        let t = self.field("title");
        self.list.rows().iter().map(|r| r.text(t).to_string()).collect()
    }
}

/// Set a data value only when it differs (the bound text is not touched).
fn set_if(ui: &mut Ui, path: &str, v: Value) {
    if ui.data(path) != Some(&v) {
        ui.set_data(path, v);
    }
}

/// The widgets for the app's UI (made after the markup is loaded).
pub fn widgets(ui: &mut Ui) -> Widgets {
    Widgets::new(ui).expect("widgets")
}
