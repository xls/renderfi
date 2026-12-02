//! A small REST client on rf-net, the way a ported web app talks to its
//! server: a list from a JSON API, a detail view, a form that posts, and a
//! live WebSocket feed.
//!
//! [`Demo`] is the app's logic (no window): it starts requests, and a
//! [`UiExecutor`] gives their results back on the UI thread as [`Msg`]s.
//! [`App`] puts it in a window. `main.rs` starts the local test server
//! ([`server`], shared with rf-net's tests) and runs the window; the tests
//! drive the same app on the headless platform.

#[path = "../../../crates/rf-net/tests/server/mod.rs"]
pub mod server;

use renderfi::{Action, Ui};
use rf_app::AppWindow;
use rf_net::{Client, Error, Json, Request, UiExecutor, WebSocket, WsEvent};
use rf_platform as pf;
use std::collections::VecDeque;
use std::time::Duration;

/// What a finished request tells the app.
pub enum Msg {
    Items(Result<Json, Error>),
    Detail(Result<Json, Error>),
    Posted(Result<Json, Error>),
}

/// How many lines of the live feed are shown.
const FEED_LINES: usize = 8;

const CSS: &str = r#"
box { flex-direction: column }
.app { width: 100%; height: 100%; background-color: #f6f7f9; color: #1d2330; font-size: 14; padding: 12; gap: 10 }
.bar { flex-direction: row; justify-content: space-between; align-items: center }
.title { font-size: 20; font-weight: bold }
.status { color: #5b6475 }
.main { flex-direction: row; gap: 12; flex-grow: 1 }
.panel { background-color: #ffffff; border-radius: 6; padding: 10; gap: 6; border: 1 solid #dde1e8 }
.list { width: 220 }
.detail { flex-grow: 1 }
.feed { width: 260 }
.h { font-weight: bold; color: #3a4252 }
.item { padding: 6 8; border-radius: 4; cursor: pointer }
.item:hover { background-color: #eef2fa }
.button { padding: 6 12; border-radius: 4; background-color: #3b6fe0; color: #ffffff; cursor: pointer; align-self: flex-start }
.button:hover { background-color: #2f5cc0 }
input { border: 1 solid #c9cfda; border-radius: 4; padding: 5 6; background-color: #ffffff }
.line { color: #3d4555; font-family: monospace; font-size: 12 }
"#;

const MARKUP: &str = r#"
<box class="app">
  <box class="bar">
    <text class="title" text="REST client"/>
    <text id="status" class="status" text={status}/>
  </box>
  <box class="main">
    <box class="panel list">
      <text class="h" text="Items"/>
      <repeat each={items}><box class="item" on-click={item.open}><text text={item.name}/></box></repeat>
      <box id="reload" class="button" on-click="reload"><text text="Reload"/></box>
    </box>
    <box class="panel detail">
      <text id="detail-name" class="h" text={detail.name}/>
      <text id="detail-text" text={detail.text}/>
      <text class="h" text="New item"/>
      <input id="name" placeholder="Name"/>
      <input id="text" placeholder="Text" on-submit="post"/>
      <box id="post" class="button" on-click="post"><text text="Post"/></box>
    </box>
    <box class="panel feed">
      <text class="h" text="Live feed (WebSocket)"/>
      <repeat each={feed}><text class="line" text={item.line}/></repeat>
    </box>
  </box>
</box>
"#;

/// The app's logic and state, without a window.
pub struct Demo {
    pub client: Client,
    pub exec: UiExecutor<Msg>,
    ws_url: String,
    pub feed: Option<WebSocket>,
    /// The feed's last lines, newest first.
    pub lines: VecDeque<String>,
    pub status: String,
    /// The items of the list: (id, name).
    pub items: Vec<(i64, String)>,
    /// Wakes the event loop (for the WebSocket's messages).
    wake: std::sync::Arc<dyn Fn() + Send + Sync>,
}

impl Demo {
    /// `api` is the base URL of the REST API, `ws` the URL of the feed.
    /// `wake` wakes the event loop from any thread.
    // region: new
    pub fn new(api: &str, ws: &str, wake: impl Fn() + Send + Sync + 'static) -> Demo {
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(wake);
        let w = wake.clone();
        let client = Client::new().base_url(api).timeout(Duration::from_secs(10));
        Demo { client, exec: UiExecutor::new(move || w()), ws_url: ws.into(), feed: None, lines: VecDeque::new(), status: String::new(), items: Vec::new(), wake }
    }
    // endregion

    pub fn new_ui(&self) -> Ui {
        let mut ui = Ui::new();
        ui.set_stylesheet("net-demo", CSS).expect("css");
        let root = ui.load_markup(MARKUP).expect("markup");
        ui.set_root(root).expect("root");
        ui
    }

    // region: start
    /// Load the list and open the feed.
    pub fn start(&mut self, ui: &mut Ui) {
        self.load_items(ui);
        let ws = self.client.websocket(self.ws_url.as_str());
        let wake = self.wake.clone();
        ws.set_notify(move || wake());
        self.feed = Some(ws);
    }
    // endregion

    fn set_status(&mut self, ui: &mut Ui, text: impl Into<String>) {
        self.status = text.into();
        ui.set_data("status", self.status.clone());
    }

    // region: fetch
    fn load_items(&mut self, ui: &mut Ui) {
        self.set_status(ui, "Loading the list...");
        let fetch = self.client.get("api/items");
        self.exec.spawn(async move { Msg::Items(async { fetch.await?.error_for_status()?.json() }.await) });
    }

    fn open(&mut self, ui: &mut Ui, id: i64) {
        self.set_status(ui, format!("Loading item {id}..."));
        let fetch = self.client.get(&format!("api/items/{id}"));
        self.exec.spawn(async move { Msg::Detail(async { fetch.await?.error_for_status()?.json() }.await) });
    }

    fn post(&mut self, ui: &mut Ui) {
        let text_of = |ui: &Ui, id: &str| ui.find(id).and_then(|n| ui.get(n, "text").ok()).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let (name, text) = (text_of(ui, "name"), text_of(ui, "text"));
        if name.trim().is_empty() {
            self.set_status(ui, "The name is missing.");
            return;
        }
        self.set_status(ui, "Posting...");
        // an HTML form post, as a web page's <form> sends it
        let fetch = self.client.fetch(Request::post("api/items").form(&[("name", name.as_str()), ("text", text.as_str())]));
        self.exec.spawn(async move { Msg::Posted(async { fetch.await?.error_for_status()?.json() }.await) });
    }
    // endregion

    /// An action of the UI.
    pub fn action(&mut self, ui: &mut Ui, a: &Action) {
        match &*a.name {
            "reload" => self.load_items(ui),
            "post" => self.post(ui),
            name => {
                if let Some(id) = name.strip_prefix("open:").and_then(|i| i.parse().ok()) {
                    self.open(ui, id);
                }
            }
        }
    }

    // region: poll
    /// Once per turn of the event loop: the results of finished requests
    /// and the feed's messages go into the UI.
    pub fn poll(&mut self, ui: &mut Ui) {
        for msg in self.exec.run() {
            self.handle(ui, msg);
        }
        let mut changed = false;
        if let Some(ws) = &mut self.feed {
            while let Some(e) = ws.try_next() {
                let line = match e {
                    WsEvent::Open { .. } => "connected".to_string(),
                    WsEvent::Text(t) => t,
                    WsEvent::Binary(b) => format!("{} bytes", b.len()),
                    WsEvent::Pong(_) => continue,
                    WsEvent::Close { code, .. } => format!("closed ({code})"),
                    WsEvent::Error(e) => format!("error: {e}"),
                };
                self.lines.push_front(line);
                self.lines.truncate(FEED_LINES);
                changed = true;
            }
        }
        if changed {
            let rows = self.lines.iter().enumerate().map(|(i, l)| renderfi::Row::new(i.to_string()).with("line", l.clone())).collect();
            ui.set_list("feed", rows);
        }
    }
    // endregion

    fn handle(&mut self, ui: &mut Ui, msg: Msg) {
        match msg {
            Msg::Items(Ok(list)) => {
                self.items = list.items().iter().map(|i| (i.get("id").as_i64().unwrap_or(0), i.get("name").as_str().unwrap_or("").to_string())).collect();
                let rows = self.items.iter().map(|(id, name)| renderfi::Row::new(id.to_string()).with("name", name.clone()).with("open", format!("open:{id}"))).collect();
                ui.set_list("items", rows);
                let n = self.items.len();
                self.set_status(ui, format!("{n} items"));
            }
            Msg::Detail(Ok(item)) => {
                ui.set_data("detail.name", item.get("name").as_str().unwrap_or("").to_string());
                ui.set_data("detail.text", item.get("text").as_str().unwrap_or("").to_string());
                self.set_status(ui, "Ready");
            }
            Msg::Posted(Ok(item)) => {
                for id in ["name", "text"] {
                    if let Some(n) = ui.find(id) {
                        let _ = ui.set(n, "text", "");
                    }
                }
                self.set_status(ui, format!("Posted {}", item.get("name").as_str().unwrap_or("")));
                self.load_items(ui);
            }
            Msg::Items(Err(e)) | Msg::Detail(Err(e)) | Msg::Posted(Err(e)) => self.set_status(ui, format!("Error: {e}")),
        }
    }
}

/// The demo in a window.
pub struct App {
    pub win: AppWindow,
    pub demo: Demo,
}

impl App {
    pub fn open(platform: &mut pf::Platform, api: &str, ws: &str) -> Result<App, pf::Error> {
        let waker = platform.waker();
        let mut demo = Demo::new(api, ws, move || waker.wake());
        let desc = pf::WindowDesc { title: "REST client (rf-net)".into(), width: 900, height: 520, app_id: "renderfi.net-demo".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let ui = demo.new_ui();
        let mut win = AppWindow::open(platform, &desc, ui, None)?;
        demo.start(&mut win.ui);
        Ok(App { win, demo })
    }

    /// One event; false to quit.
    pub fn event(&mut self, event: pf::Event) -> bool {
        if let pf::Event::CloseRequested { .. } = event {
            return false;
        }
        for a in self.win.event(&event) {
            self.demo.action(&mut self.win.ui, &a);
        }
        true
    }

    /// After the events of a turn: results in, then draw.
    pub fn frame(&mut self) {
        self.demo.poll(&mut self.win.ui);
        self.win.draw();
    }

    pub fn timeout(&self) -> Option<Duration> {
        self.win.timeout()
    }
}
