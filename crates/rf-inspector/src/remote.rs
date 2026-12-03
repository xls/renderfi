//! The inspector for an app in another process: the same panel, with the
//! protocol's socket in place of the agent in the same process, and the
//! app's picture beside it.
//!
//! ```text
//! +----------------------------+------------------+
//! | the app's picture          | the inspector    |
//! | (frames on request, only   | panel (tree,     |
//! |  the box that changed)     |  tabs)           |
//! +----------------------------+------------------+
//! ```
//!
//! The picture comes from `Page.captureFrame`: the app draws it with the
//! CPU renderer at the scale that fits, and sends only what changed since
//! the frame shown. The pointer over the picture goes to the app
//! (`Input.dispatchMouseEvent`): hover, click and scroll it, or pick an
//! element with the Pick button. The app must serve the protocol: a debug
//! build does, a release build only when the app allows it
//! (`rf_app::tools::Tools::release_protocol`). The socket is local only.
//!
//! The app can also be on another device (a phone): then the connection
//! is the app's remote listener, paired with the code the app shows
//! (`rf_inspect::Client::connect_device`, [`RemoteInspector::with_client`]).
//!
//! A host can put one more panel under the app's picture
//! ([`RemoteInspector::extra_pane`]): `rf-inspect-ui` mounts the profiler
//! there and feeds it from the app's `Profiler.data` events
//! ([`RemoteLink::take_events`]).
//!
//! The program `rf-inspect-ui` (tools/rf-inspect-ui) puts this into a
//! window; tests drive it headless.

use crate::link::{Ancestor, Link};
use crate::view::View;
use renderfi::{Action, Error as UiError, Input, NodeId, PointerButton, Ui};
use rf_inspect::{Client, Endpoint, Error, FrameBuffer, Json, Versions};
use rf_tool::{Mode, Placement};
use std::time::Duration;
use renderfi::time::Instant;

/// The look of the window around the panel.
const STYLE: &str = r#"
.rmt-root { width: 100%; height: 100%; flex-direction: row; background-color: var(--rf-panel, #26282d); color: var(--rf-fg, #d8dbe0); font-size: 12 }
.rmt-app { flex-grow: 1; flex-basis: 0; min-width: 0; flex-direction: column; background-color: #15161a }
.rmt-bar { flex-direction: row; align-items: center; flex-shrink: 0; height: 26; gap: 8; padding: 0 10; background-color: var(--rf-header, #2f3238); white-space: nowrap; overflow: hidden }
.rmt-name { font-weight: bold; flex-shrink: 0 }
.rmt-state { color: var(--rf-muted, #9aa0aa); flex-grow: 1; flex-shrink: 1; min-width: 0; overflow: hidden }
.rmt-btn { display: none; flex-shrink: 0; padding: 2 10; border-radius: 4; background-color: var(--rf-line, #3a3d44) }
.rmt-btn.has { display: flex }
.rmt-btn.on { background-color: var(--rf-accent, #3b6fd4) }
.rmt-extra { display: none; flex-direction: column; flex-shrink: 0; height: 46%; min-height: 0; border-top-width: 1; border-color: var(--rf-line, #3a3d44) }
.rmt-extra.on { display: flex }
.rmt-pane { flex-grow: 1; flex-basis: 0; min-height: 0; align-items: center; justify-content: center; overflow: hidden }
.rmt-shot { flex-shrink: 0; box-shadow: 0 2 16 rgba(0, 0, 0, 0.5) }
.rmt-side { width: 440; flex-shrink: 0; flex-direction: column; min-height: 0; border-left-width: 1; border-color: var(--rf-line, #3a3d44) }
.rmt-side .ins-detach { display: none }
"#;

const MARKUP: &str = r#"
<box class="rmt-root">
  <box class="rmt-app">
    <box class="rmt-bar"><text class="rmt-name"></text><text class="rmt-state"></text><box class="rmt-btn" role="button" on-click="rf-remote:extra"><text class="rmt-btn-text"></text></box></box>
    <box class="rmt-pane"><image class="rmt-shot" src="rf-remote-app"/></box>
    <box class="rmt-extra"/>
  </box>
  <box class="rmt-side"/>
</box>"#;

/// The name of the image that holds the app's picture.
const PICTURE: &str = "rf-remote-app";

/// How often the app is asked what changed, and for a new picture.
const POLL: Duration = Duration::from_millis(50);
/// How often the panel follows the app at most.
const REFRESH: Duration = Duration::from_millis(100);
/// After the app said that it has no picture (a build without the CPU
/// renderer, as on a phone), it is asked again only this often.
const NO_PICTURE: Duration = Duration::from_secs(5);
/// The most events kept for the host ([`RemoteLink::take_events`]).
const MAX_EVENTS: usize = 512;

fn failed(message: String) -> Error {
    Error { code: -32000, message }
}

/// The protocol over the socket, as the panel's [`Link`].
pub struct RemoteLink {
    client: Client,
    /// The last answer of `Inspector.getVersions`.
    state: Json,
}

impl RemoteLink {
    /// Connect to the app of `endpoint`. Returns the link and what the app
    /// says about itself (`Inspector.attach`).
    pub fn connect(endpoint: &Endpoint) -> Result<(RemoteLink, Json), String> {
        let (client, info) = Client::connect(endpoint)?;
        Ok((RemoteLink::from_client(client)?, info))
    }

    /// A link over a connection that is attached already (an app on
    /// another device, paired with its code: `Client::connect_device`).
    pub fn from_client(client: Client) -> Result<RemoteLink, String> {
        let mut link = RemoteLink { client, state: Json::Null };
        link.poll()?;
        Ok(link)
    }

    /// Ask the app what changed (`Inspector.getVersions`).
    pub fn poll(&mut self) -> Result<(), String> {
        self.state = self.client.call("Inspector.getVersions", Json::Null)?;
        // (the panel uses no events: the numbers say what changed. The
        // profiler's packets are kept for the host, up to a limit.)
        let events = &mut self.client.events;
        events.retain(|e| e.get("method").as_str().is_some_and(|m| m.starts_with("Profiler.")));
        if events.len() > MAX_EVENTS {
            events.drain(..events.len() - MAX_EVENTS);
        }
        Ok(())
    }

    /// The events the app sent that the panel does not use itself: the
    /// profiler stream (`Profiler.data`, after `Profiler.enable`), oldest
    /// first. They come in with the answers of the panel's own calls,
    /// that is with each [`RemoteLink::poll`].
    pub fn take_events(&mut self) -> Vec<Json> {
        self.client.events.drain(..).collect()
    }

    /// The node picked last in the app, and the part when the pick was on a part.
    pub fn picked(&self) -> (Option<NodeId>, Option<String>) {
        (self.state.get("picked").as_u64().filter(|n| *n > 0).map(NodeId), self.state.get("pickedPart").as_str().map(str::to_string))
    }

    /// The connection, for calls of a tool's own.
    pub fn client(&mut self) -> &mut Client {
        &mut self.client
    }
}

impl Link for RemoteLink {
    fn call(&mut self, method: &str, params: &Json) -> Result<Json, Error> {
        self.client.call(method, params.clone()).map_err(failed)
    }
    fn versions(&mut self) -> Versions {
        let n = |k: &str| self.state.get(k).as_u64().unwrap_or(0);
        Versions { tree: n("tree"), props: n("props"), style: n("style"), pick: n("pick"), edit: n("edit"), parts: n("parts"), log: n("log"), signals: n("signals") }
    }
    fn pick_mode(&self) -> bool {
        self.state.get("pickMode").as_bool() == Some(true)
    }
    fn set_pick_mode(&mut self, on: bool) {
        if self.client.call("Overlay.setInspectMode", Json::obj([("mode", if on { "searchForNode" } else { "none" }.into())])).is_ok() {
            self.state.set("pickMode", on);
        }
    }
    fn editing(&self) -> bool {
        self.state.get("editing").as_bool() == Some(true)
    }
    fn edit_event(&mut self, _input: &Input) -> bool {
        // (a palette entry cannot be dragged into a picture: a click places it)
        false
    }
    fn root(&mut self) -> Option<NodeId> {
        self.state.get("root").as_u64().filter(|n| *n > 0).map(NodeId)
    }
    fn ancestors(&mut self, node: NodeId) -> Option<Vec<Ancestor>> {
        let got = self.client.call("Renderfi.getAncestors", Json::obj([("nodeId", node.0.into())])).ok()?;
        Some(got.get("nodes").items().iter().filter_map(|n| Some((NodeId(n.get("nodeId").as_u64()?), n.get("partId").as_str().map(str::to_string)))).collect())
    }
}

/// The parts of the window.
struct Nodes {
    shot: NodeId,
    pane: NodeId,
    side: NodeId,
    name: NodeId,
    state: NodeId,
    /// The host's panel under the picture, and its button in the bar.
    extra: NodeId,
    extra_button: NodeId,
    extra_title: NodeId,
}

/// The inspector of an app in another process: a UI of its own with the
/// app's picture and the inspector's panel. See the module text.
pub struct RemoteInspector {
    link: RemoteLink,
    ui: Ui,
    view: View,
    place: Placement,
    nodes: Nodes,
    /// The app's picture as the tool has it.
    picture: FrameBuffer,
    /// The scale the picture was asked for.
    scale: f32,
    /// What the app said when it was attached.
    info: Json,
    polled: Option<Instant>,
    refreshed: Option<Instant>,
    /// A button is held over the picture: the app gets the pointer until it is let go.
    holding: bool,
    /// The connection broke: why.
    broken: Option<String>,
    closed: bool,
    /// The app has no picture: when it was asked last.
    no_picture: Option<Instant>,
    /// The host's panel is on show.
    extra_open: bool,
    /// The host has a panel: the UI's actions are kept for it.
    has_extra: bool,
    actions: Vec<Action>,
}

impl RemoteInspector {
    /// Connect to an app and make the inspector's UI (with the bundled fonts).
    pub fn connect(endpoint: &Endpoint) -> Result<RemoteInspector, String> {
        let mut ui = Ui::with_threads(1);
        ui.load_default_fonts();
        RemoteInspector::with_ui(endpoint, ui)
    }

    /// The same in a UI the caller made (its fonts, its theme variables).
    pub fn with_ui(endpoint: &Endpoint, ui: Ui) -> Result<RemoteInspector, String> {
        let (link, info) = RemoteLink::connect(endpoint)?;
        RemoteInspector::build(link, info, ui)
    }

    /// The inspector over a connection that is attached already, with
    /// what the app said when it attached: an app on another device,
    /// paired with its code (`rf_inspect::Client::connect_device`).
    pub fn with_client(client: Client, info: Json, ui: Ui) -> Result<RemoteInspector, String> {
        RemoteInspector::build(RemoteLink::from_client(client)?, info, ui)
    }

    fn build(link: RemoteLink, info: Json, mut ui: Ui) -> Result<RemoteInspector, String> {
        let ui_err = |e: UiError| e.to_string();
        // the tool's own UI is never inspected itself
        ui.set_mode(renderfi::Mode::Release);
        ui.set_stylesheet("rf-inspect-remote", STYLE).map_err(|_| "the window's stylesheet does not parse".to_string())?;
        let root = ui.load_markup(MARKUP).map_err(|_| "the window's markup does not load".to_string())?;
        ui.set_root(root).map_err(ui_err)?;
        let part = |class: &str| ui.find_by_class(class).first().copied().ok_or_else(|| format!("no .{class}"));
        let nodes = Nodes { shot: part("rmt-shot")?, pane: part("rmt-pane")?, side: part("rmt-side")?, name: part("rmt-name")?, state: part("rmt-state")?, extra: part("rmt-extra")?, extra_button: part("rmt-btn")?, extra_title: part("rmt-btn-text")? };
        let mut place = Placement::new(Mode::Panel);
        place.mount(nodes.side);
        place.open = true;
        let mut view = View::default();
        view.build(&mut ui, Some(nodes.side), false).map_err(ui_err)?;
        let title = format!("{} (pid {}, {})", text(info.get("app")), info.get("pid").as_u64().unwrap_or(0), text(info.get("mode")));
        ui.set(nodes.name, "text", title.as_str()).map_err(ui_err)?;
        let mut me = RemoteInspector { link, ui, view, place, nodes, picture: FrameBuffer::default(), scale: 1.0, info, polled: None, refreshed: None, holding: false, broken: None, closed: false, no_picture: None, extra_open: false, has_extra: false, actions: Vec::new() };
        // the Signals tab's change log, while the tool is attached
        let _ = me.link.call("Signals.enable", &Json::Null);
        let root = me.link.root();
        me.view.select(&mut me.link, root);
        me.view.dirty = true;
        Ok(me)
    }

    /// The inspector's UI: draw it in a window.
    pub fn ui(&self) -> &Ui {
        &self.ui
    }

    pub fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }

    /// The protocol connection.
    pub fn link(&mut self) -> &mut RemoteLink {
        &mut self.link
    }

    /// What the app said when it was attached (app, pid, mode, viewport...).
    pub fn info(&self) -> &Json {
        &self.info
    }

    /// A panel of the host's own under the app's picture, with a button
    /// called `title` in the bar that shows and hides it. Returns the node
    /// to put the panel into (`rf-inspect-ui` mounts the profiler there).
    /// From then on the UI's actions are kept for the host
    /// ([`RemoteInspector::take_actions`]).
    pub fn extra_pane(&mut self, title: &str) -> NodeId {
        self.has_extra = true;
        let _ = self.ui.set(self.nodes.extra_title, "text", title);
        let _ = self.ui.set_class(self.nodes.extra_button, "has", true);
        self.nodes.extra
    }

    /// The host's panel is on show ([`RemoteInspector::extra_pane`]).
    pub fn extra_open(&self) -> bool {
        self.extra_open
    }

    /// Show or hide the host's panel (the button in the bar does the same).
    pub fn set_extra_open(&mut self, open: bool) {
        self.extra_open = open && self.has_extra;
        let _ = self.ui.set_class(self.nodes.extra, "on", self.extra_open);
        let _ = self.ui.set_class(self.nodes.extra_button, "on", self.extra_open);
    }

    /// The actions of the tool's UI since the last call, for the host's
    /// panel (the profiler's buttons). Empty without
    /// [`RemoteInspector::extra_pane`].
    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    /// The UI's actions: the bar's button, and the rest for the host.
    fn keep_actions(&mut self, actions: &[Action]) {
        if !self.has_extra {
            return;
        }
        if actions.iter().any(|a| &*a.name == "rf-remote:extra" && a.event == "click") {
            self.set_extra_open(!self.extra_open);
        }
        self.actions.extend(actions.iter().filter(|a| !a.name.starts_with("rf-remote:")).cloned());
    }

    /// The node the panel shows.
    pub fn selected(&self) -> Option<NodeId> {
        self.view.selected
    }

    /// The app's picture as the tool has it.
    pub fn picture(&self) -> &FrameBuffer {
        &self.picture
    }

    /// The connection broke: why. The window says so; the tool can end.
    pub fn broken(&self) -> Option<&str> {
        self.broken.as_deref()
    }

    /// The panel's close button was pressed.
    pub fn closed(&self) -> bool {
        self.closed
    }

    /// A part of the panel, for tests: as `Inspector::node`.
    pub fn node(&self, part: &str) -> Option<NodeId> {
        match part {
            "picture" => Some(self.nodes.shot),
            "extra" => Some(self.nodes.extra),
            "extra-button" => Some(self.nodes.extra_button),
            _ => self.view.node(part),
        }
    }

    /// The app's point under a point of the picture, when it is over it.
    fn app_point(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let r = self.ui.screen_rect(self.nodes.shot)?;
        let inside = x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height;
        let s = self.scale.max(0.01);
        (inside || self.holding).then(|| (((x - r.x) / s).max(0.0), ((y - r.y) / s).max(0.0)))
    }

    /// Send the pointer to the app (`Input.dispatchMouseEvent`).
    fn send_pointer(&mut self, kind: &str, (x, y): (f32, f32), button: Option<PointerButton>, delta: (f32, f32)) {
        let mut p = Json::obj([("type", kind.into()), ("x", x.into()), ("y", y.into())]);
        if let Some(b) = button {
            p.set("button", match b {
                PointerButton::Secondary => "right",
                PointerButton::Middle => "middle",
                _ => "left",
            });
        }
        if delta != (0.0, 0.0) {
            p.set("deltaX", delta.0).set("deltaY", delta.1);
        }
        if let Err(e) = self.link.call("Input.dispatchMouseEvent", &p) {
            self.broken = Some(e.message);
        }
        self.polled = None; // (ask at once what the input did)
    }

    /// An input event of the tool's window. True when something used it.
    pub fn event(&mut self, input: &Input) -> bool {
        // the pointer over the app's picture goes to the app
        match *input {
            Input::PointerMove { x, y } => {
                if let Some(at) = self.app_point(x, y) {
                    self.send_pointer("mouseMoved", at, None, (0.0, 0.0));
                }
            }
            Input::PointerDown { x, y, button, .. } => {
                if let Some(at) = self.app_point(x, y) {
                    self.holding = true;
                    self.send_pointer("mousePressed", at, Some(button), (0.0, 0.0));
                    return true;
                }
            }
            Input::PointerUp { x, y, button } if self.holding => {
                self.holding = false;
                if let Some(at) = self.app_point(x, y) {
                    self.send_pointer("mouseReleased", at, Some(button), (0.0, 0.0));
                }
                return true;
            }
            Input::Wheel { dx, dy } => {
                if let Some(at) = self.ui.pointer().and_then(|(x, y)| self.app_point(x, y)) {
                    self.send_pointer("mouseWheel", at, None, (dx, dy));
                    return true;
                }
            }
            _ => {}
        }
        let actions = self.ui.input(input.clone());
        self.keep_actions(&actions);
        let commands = self.view.commands(&self.ui, &actions);
        let hovered = self.view.hover_target(&self.ui);
        self.closed |= self.view.run(&mut self.link, &mut self.place, commands);
        self.view.set_hover(&mut self.link, hovered);
        true
    }

    /// Pasted text for a field of the panel.
    pub fn insert_text(&mut self, text: &str) {
        let actions = self.ui.insert_text(text);
        self.keep_actions(&actions);
        let commands = self.view.commands(&self.ui, &actions);
        self.closed |= self.view.run(&mut self.link, &mut self.place, commands);
    }

    /// Once per turn of the tool's loop, for a window of `width x height`
    /// logical pixels: ask the app what changed, follow a pick, bring the
    /// panel and the picture up to date. True when the window must be
    /// drawn again.
    pub fn frame(&mut self, width: f32, height: f32) -> bool {
        self.ui.update(width, height);
        if self.broken.is_some() {
            return self.ui.needs_render(width, height);
        }
        let now = Instant::now();
        if self.polled.is_none_or(|t| now.duration_since(t) >= POLL) {
            self.polled = Some(now);
            if let Err(e) = self.link.poll() {
                self.broken = Some(e);
                let _ = self.ui.set(self.nodes.state, "text", format!("the connection broke: {}", self.broken.as_deref().unwrap_or("")).as_str());
                return self.ui.needs_render(width, height);
            }
            self.update_picture();
        }
        // a pick in the app selects the node
        let versions = self.link.versions();
        if versions.pick != self.view.pick_seen {
            self.view.pick_seen = versions.pick;
            let (node, part) = self.link.picked();
            match (node, part.as_deref()) {
                (Some(owner), Some(part)) => self.view.select_part(&mut self.link, owner, part),
                _ => self.view.select(&mut self.link, node),
            }
            self.view.picked(node, part.as_deref());
        }
        let due = self.refreshed.is_none_or(|t| now.duration_since(t) >= REFRESH);
        if self.view.dirty || ((versions != self.view.seen || self.view.wants_tick()) && due) {
            self.refreshed = Some(now);
            // (not "docked": the panel's own nodes are in another UI, their ids say nothing about the app's)
            self.view.gather(&mut self.link, false);
        }
        let picking = self.link.pick_mode();
        let state = if picking { "picking: point at an element in the picture and click" } else { "the pointer over the picture goes to the app" };
        // (while the app has no picture, the line says why)
        if picking || self.no_picture.is_none() {
            let _ = self.ui.set(self.nodes.state, "text", state);
        }
        let changed = self.view.sync(&mut self.ui, false, picking);
        self.ui.needs_render(width, height) || changed
    }

    /// How long the tool's loop may sleep: the next look at the app.
    pub fn timeout(&self) -> Duration {
        self.polled.map_or(Duration::ZERO, |t| POLL.saturating_sub(t.elapsed()))
    }

    /// Ask for the app's picture: only the box that changed, at the scale
    /// that fits the pane.
    fn update_picture(&mut self) {
        if self.no_picture.is_some_and(|t| t.elapsed() < NO_PICTURE) {
            return;
        }
        let Some(pane) = self.ui.screen_rect(self.nodes.pane) else { return };
        let viewport = self.info.get("viewport").items().iter().filter_map(Json::as_f64).collect::<Vec<_>>();
        let (aw, ah) = match (self.picture.width, viewport.as_slice()) {
            (w, _) if w > 0 => (self.picture.width as f32 / self.scale, self.picture.height as f32 / self.scale),
            (_, [w, h]) => (*w as f32, *h as f32),
            _ => (pane.width, pane.height),
        };
        let fit = ((pane.width - 16.0) / aw.max(1.0)).min((pane.height - 16.0) / ah.max(1.0)).clamp(0.05, 1.0);
        // (a new scale only when it is clearly another: each one is a whole new picture)
        let scale = if (fit - self.scale).abs() > 0.02 { (fit * 100.0).floor() / 100.0 } else { self.scale };
        let since = if scale == self.scale { self.picture.frame } else { 0 };
        let got = match self.link.call("Page.captureFrame", &Json::obj([("scale", scale.into()), ("since", since.into())])) {
            Ok(j) => j,
            Err(e) => {
                let _ = self.ui.set(self.nodes.state, "text", format!("no picture: {}", e.message).as_str());
                self.no_picture = Some(Instant::now());
                return;
            }
        };
        self.no_picture = None;
        self.scale = got.get("scale").as_f64().map_or(scale, |s| s as f32);
        match self.picture.apply(&got) {
            Ok(true) => {
                let (w, h) = (self.picture.width, self.picture.height);
                self.ui.set_image(PICTURE, w, h, self.picture.pixels.clone());
                let _ = self.ui.set(self.nodes.shot, "style", format!("width: {w}; height: {h}").as_str());
            }
            Ok(false) => {}
            Err(e) => {
                // (start again with a whole picture)
                self.picture = FrameBuffer::default();
                let _ = self.ui.set(self.nodes.state, "text", e.as_str());
            }
        }
    }
}

fn text(v: &Json) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}
