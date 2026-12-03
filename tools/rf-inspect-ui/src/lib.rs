//! The viewer of `rf-inspect-ui`: the inspector and the profiler for an
//! app in another process or on another device, as one UI to draw in a
//! window.
//!
//! ```text
//! +----------------------------+------------------+
//! | the app's picture          | the inspector    |
//! +----------------------------+ panel            |
//! | the profiler (the Profiler |                  |
//! | button shows and hides it) |                  |
//! +----------------------------+------------------+
//! ```
//!
//! Both are the tools an app has inside (`rf_inspector`, `rf_profiler`),
//! with another source of data:
//!
//! - the inspector's panel reaches the app through the protocol
//!   (`rf_inspector::RemoteInspector`);
//! - the profiler shows the app's trace records, which come as
//!   `Profiler.data` events over the same connection
//!   (`Profiler::set_remote`, `Profiler::feed`). The viewer asks for them
//!   (`Profiler.enable`) only while the profiler's panel is on show, so an
//!   app that is only inspected records nothing.
//!
//! With `--listen` the apps dial the tool (`RF_INSPECT=connect`): a
//! [`Hub`] takes them as they come, one viewer per app, and shows one at a
//! time.
//!
//! `main.rs` puts the viewer into a window. The tests drive it headless.

use renderfi::{Input, Ui};
use rf_inspect::{AppListener, Arrival, Client, Endpoint, Json};
use std::net::{IpAddr, SocketAddr};
use rf_inspector::RemoteInspector;
use rf_profiler::Profiler;
use std::time::Duration;

/// The inspector and the profiler of one app.
pub struct Viewer {
    inspector: RemoteInspector,
    profiler: Profiler,
    /// `Profiler.enable` was sent, and no `Profiler.disable` after it.
    subscribed: bool,
    /// Records and events of the profiler stream so far.
    records: u64,
    events: u64,
    /// A packet did not read: why (the viewer goes on with the next one).
    stream_error: Option<String>,
}

impl Viewer {
    /// The viewer for an app of this computer (its local socket).
    pub fn local(endpoint: &Endpoint) -> Result<Viewer, String> {
        let (client, info) = Client::connect(endpoint)?;
        Viewer::new(client, info)
    }

    /// The viewer for an app on another device: `address` is `host:port`
    /// of its remote listener, or of a port forwarded to it over USB.
    /// `code` is the pairing code the app shows; `ask` is called when a
    /// code is needed and none was given (see
    /// `rf_inspect::Client::connect_device`).
    pub fn remote(address: &str, code: Option<&str>, ask: &mut dyn FnMut() -> Option<String>) -> Result<Viewer, String> {
        let (client, info) = Client::connect_device(address, code, ask)?;
        Viewer::new(client, info)
    }

    /// The viewer over a connection that is attached, with what the app
    /// said when it attached.
    pub fn new(client: Client, info: Json) -> Result<Viewer, String> {
        let mut ui = Ui::with_threads(1);
        ui.load_default_fonts();
        let mut inspector = RemoteInspector::with_client(client, info, ui)?;
        let options = rf_profiler::Options { hotkey: None, background: false, open_at_start: false, mode: rf_profiler::Mode::Panel, ..Default::default() };
        let mut profiler = Profiler::with_options(inspector.ui_mut(), options).map_err(|e| e.to_string())?;
        // the records are the app's, never this tool's own
        profiler.set_remote(true);
        let pane = inspector.extra_pane("Profiler");
        profiler.mount(inspector.ui_mut(), pane).map_err(|e| e.to_string())?;
        Ok(Viewer { inspector, profiler, subscribed: false, records: 0, events: 0, stream_error: None })
    }

    /// The viewer's UI: draw it in a window.
    pub fn ui_mut(&mut self) -> &mut Ui {
        self.inspector.ui_mut()
    }

    pub fn inspector(&mut self) -> &mut RemoteInspector {
        &mut self.inspector
    }

    pub fn profiler(&mut self) -> &mut Profiler {
        &mut self.profiler
    }

    /// Show or hide the profiler (the Profiler button does the same). The
    /// app records and sends its trace only while it is on show.
    pub fn show_profiler(&mut self, on: bool) {
        self.inspector.set_extra_open(on);
    }

    pub fn profiler_shown(&self) -> bool {
        self.inspector.extra_open()
    }

    /// Records and `Profiler.data` events that came so far.
    pub fn stream_counts(&self) -> (u64, u64) {
        (self.records, self.events)
    }

    /// A packet of the profiler stream did not read: why.
    pub fn stream_error(&self) -> Option<&str> {
        self.stream_error.as_deref()
    }

    /// The connection broke: why.
    pub fn broken(&self) -> Option<&str> {
        self.inspector.broken()
    }

    /// The inspector's close button was pressed.
    pub fn closed(&self) -> bool {
        self.inspector.closed()
    }

    /// An input event of the window.
    pub fn event(&mut self, input: &Input) -> bool {
        self.inspector.event(input)
    }

    /// Pasted text for a field.
    pub fn insert_text(&mut self, text: &str) {
        self.inspector.insert_text(text);
    }

    /// How long the loop may sleep: the next look at the app.
    pub fn timeout(&self) -> Duration {
        self.inspector.timeout()
    }

    /// Ask for the profiler stream while the profiler is on show, and
    /// stop it when it is hidden.
    fn follow_subscription(&mut self) {
        let wanted = self.inspector.extra_open() && self.inspector.broken().is_none();
        if wanted == self.subscribed {
            return;
        }
        let method = if wanted { "Profiler.enable" } else { "Profiler.disable" };
        match self.inspector.link().client().call(method, Json::Null) {
            Ok(_) => self.subscribed = wanted,
            // (an app built before the profiler stream: say so once, and do not ask each turn)
            Err(e) => {
                self.stream_error = Some(e);
                self.subscribed = wanted;
            }
        }
    }

    /// Give the profiler the packets that came with the last answers.
    fn feed(&mut self) {
        for event in self.inspector.link().take_events() {
            if event.get("method").as_str() != Some("Profiler.data") || !self.subscribed {
                continue;
            }
            let p = event.get("params");
            let names: Vec<&str> = p.get("names").items().iter().filter_map(Json::as_str).collect();
            let Some(data) = p.get("data").as_str().and_then(rf_inspect::base64_decode) else {
                self.stream_error = Some("a Profiler.data event without data".into());
                continue;
            };
            match self.profiler.feed(p.get("firstName").as_u64().unwrap_or(1) as u32, &names, &data, p.get("dropped").as_u64().unwrap_or(0)) {
                Ok(records) => {
                    self.records += records as u64;
                    self.events += 1;
                }
                Err(e) => self.stream_error = Some(e.to_string()),
            }
        }
    }

    /// Once per turn of the loop, for a window of `width x height` logical
    /// pixels: follow the app (the inspector's panel, the picture, the
    /// profiler's records). True when the window must be drawn again.
    pub fn frame(&mut self, width: f32, height: f32) -> bool {
        self.follow_subscription();
        let mut changed = self.inspector.frame(width, height);
        self.feed();
        // the profiler's buttons and fields are in the inspector's UI
        for action in self.inspector.take_actions() {
            self.profiler.handle(self.inspector.ui_mut(), &action);
        }
        changed |= self.profiler.frame(self.inspector.ui_mut());
        changed | self.inspector.ui_mut().needs_render(width, height)
    }
}

/// One app that dialed the tool.
pub struct HubApp {
    /// The app's name (what it said when it attached).
    pub name: String,
    /// Where it dialed from.
    pub peer: IpAddr,
    pub viewer: Viewer,
}

/// The apps that dialed a tool that listens (`rf-inspect-ui --listen`):
/// a viewer for each, one of them on show. An app that dials again (its
/// connection broke) takes the place of its old viewer: the same name
/// from the same address.
pub struct Hub {
    listener: AppListener,
    apps: Vec<HubApp>,
    current: usize,
    /// Each new viewer shows the profiler at the start (`--profiler`).
    pub profiler_at_start: bool,
}

impl Hub {
    /// Listen on `address` for apps that prove `key` (`None`: a new key).
    pub fn listen(address: SocketAddr, key: Option<String>) -> Result<Hub, String> {
        let listener = AppListener::bind(address, key).map_err(|e| format!("cannot listen on {address}: {e}"))?;
        Ok(Hub { listener, apps: Vec::new(), current: 0, profiler_at_start: false })
    }

    pub fn listener(&self) -> &AppListener {
        &self.listener
    }

    /// Take the apps that came in, and the connections that were
    /// refused. Returns what to tell the person, one line each.
    pub fn poll(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        while let Some(arrival) = self.listener.try_next() {
            match arrival {
                Arrival::App { client, info, peer } => {
                    let name = info.get("app").as_str().unwrap_or("app").to_string();
                    let mut viewer = match Viewer::new(client, info) {
                        Ok(v) => v,
                        Err(e) => {
                            out.push(format!("{name} from {}: no viewer: {e}", peer.ip()));
                            continue;
                        }
                    };
                    viewer.show_profiler(self.profiler_at_start);
                    let app = HubApp { name: name.clone(), peer: peer.ip(), viewer };
                    // the same app again: an app dials one connection at a time, so
                    // its old one broke (the network dropped). In the old one's place.
                    match self.apps.iter().position(|a| a.name == name && a.peer == peer.ip()) {
                        Some(i) => {
                            self.apps[i] = app;
                            out.push(format!("{name} from {} dialed in again", peer.ip()));
                        }
                        None => {
                            self.apps.push(app);
                            out.push(format!("{name} from {} dialed in", peer.ip()));
                        }
                    }
                    if self.apps.len() > 1 {
                        out.push(self.listing());
                    }
                }
                Arrival::Refused { peer, app, why } => out.push(format!("{} from {} was refused: {why}", app.as_deref().unwrap_or("a connection"), peer.ip())),
            }
        }
        out
    }

    /// The apps so far.
    pub fn apps(&self) -> &[HubApp] {
        &self.apps
    }

    /// The index of the app on show.
    pub fn current_index(&self) -> usize {
        self.current
    }

    /// The viewer of the app on show. `None` before the first app.
    pub fn current(&mut self) -> Option<&mut Viewer> {
        self.apps.get_mut(self.current).map(|a| &mut a.viewer)
    }

    /// Show app number `i` (from 0).
    pub fn select(&mut self, i: usize) {
        if i < self.apps.len() {
            self.current = i;
        }
    }

    /// Show the next app (Ctrl+Tab in the window).
    pub fn next_app(&mut self) {
        if !self.apps.is_empty() {
            self.current = (self.current + 1) % self.apps.len();
        }
    }

    /// The title of the window: the app on show, and how many there are.
    pub fn title(&self) -> String {
        match self.apps.get(self.current) {
            None => format!("Inspector: waiting for apps on port {}", self.listener.address().port()),
            Some(a) if self.apps.len() == 1 => format!("Inspector: {} ({})", a.name, a.peer),
            Some(a) => format!("Inspector: {} ({}), app {} of {} (Ctrl+Tab: the next)", a.name, a.peer, self.current + 1, self.apps.len()),
        }
    }

    /// The apps as a list for the terminal.
    pub fn listing(&self) -> String {
        let mut text = String::from("apps (Ctrl+Tab in the window shows the next):");
        for (i, a) in self.apps.iter().enumerate() {
            let state = if a.viewer.broken().is_some() { ", gone" } else { "" };
            let shown = if i == self.current { "  <- on show" } else { "" };
            text.push_str(&format!("\n  {}. {} ({}{state}){shown}", i + 1, a.name, a.peer));
        }
        text
    }
}
