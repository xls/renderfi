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
//! `main.rs` puts the viewer into a window. The tests drive it headless.

use renderfi::{Input, Ui};
use rf_inspect::{Client, Endpoint, Json};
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
