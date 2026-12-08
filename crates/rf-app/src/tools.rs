//! The developer tools as add-ins ([`crate::add_in`]): the profiler
//! (rf-profiler), the inspector (rf-inspector) with the layout editor, and
//! the inspection protocol (rf-inspect) for outside tools. One line in the
//! app:
//!
//! ```no_run
//! # let mut ui = renderfi::Ui::new();
//! rf_app::tools::install(&mut ui);
//! ```
//!
//! That is all: the app's loop needs no other call. `FrameClock`,
//! `Renderer::draw`, `Ui::input`, `AppWindow` and `run` give the tools
//! their events, turns and pictures by themselves.
//!
//! | keys | tool |
//! |------|------|
//! | Ctrl+Shift+P | the profiler: show and hide |
//! | Ctrl+Shift+I | the inspector: show and hide |
//! | Ctrl+Shift+C | the inspector: pick an element |
//! | Ctrl+Shift+E | the layout editor: on and off |
//!
//! Each tool is shown over the app, in a panel of the app ([`ToolAddIn`]:
//! the app mounts it, see `Tool::mount`) or in a top-level window of its own
//! (`rf_tool::Mode`). The own windows share the app's GPU device and fonts.
//!
//! **No line at all.** With `RF_TOOLS=1`, `RF_MODE=debug` or
//! `RF_MODE=editor` in the environment, rf-app installs the tools by
//! itself at the first frame of each app window. `RF_TOOLS=0` keeps them
//! out.
//!
//! **Security.** The profiler, the inspector and the editor are UIs in the
//! app's window: only the person at the screen uses them. The protocol is
//! different: its socket lets a client read the UI and click and type in
//! it. So:
//!
//! - the socket is local only: a Unix socket in a folder only the user can
//!   read (TCP on 127.0.0.1 on Windows and with `RF_INSPECT=tcp`);
//! - it opens in debug and editor mode (not on the headless backend, where
//!   tests run) or when `RF_INSPECT` is set; `RF_INSPECT=0` keeps it shut;
//! - a release build never opens it because of the environment alone: the
//!   app must say so in code with [`Protocol::LocalOnlyInRelease`], for
//!   example behind a command line flag of its own.
//!
//! **Remote devices.** An app on a phone is inspected and profiled from
//! the desktop (`rf-inspect-ui --connect`, `rf-inspect --connect`). With
//! `RF_INSPECT=remote` the protocol also listens on the device's own
//! 127.0.0.1 (for a port forwarded over USB), with `RF_INSPECT=lan` on its
//! address in the local network; `RF_INSPECT_PORT` is the port. A client
//! there attaches with the **pairing code** that the app shows in a small
//! banner and in the log ([`pairing`]). The listener is in debug builds
//! and in builds with the feature `remote-inspect`; any other release
//! build has no such code, whatever the environment says
//! (`rf_inspect::REMOTE_BUILT`). The feature is the app's yes for release
//! builds: with it the remote listener needs no
//! [`Protocol::LocalOnlyInRelease`], only the variable. See
//! docs/guide/inspecting.md, "Remote devices".
//!
//! **The other way round** (Wi-Fi, or USB with `adb reverse`): with
//! `RF_INSPECT=connect` the app listens nowhere; it dials the desktop tool
//! at `RF_INSPECT_HOST` (`host:port`, which `rf-inspect-ui --listen`
//! prints) and proves `RF_INSPECT_KEY`, the key the tool printed. It
//! dials again when the connection ends. The banner shows what it dials
//! and why it failed until a desktop tool is attached ([`dialing`]). The
//! same build rule holds.
//!
//! **Measurement.** A tool over the app or in its own window is a UI of
//! its own: its style, layout, drawing and present run on the tool's trace
//! lane ("profiler", "inspector"), with no frame mark; its GPU time goes to
//! "GPU tools" ([`Renderer::for_tool_window`]). An own window's present
//! never waits for the display, and it draws only when its picture
//! changes, at most 60 times a second.

use crate::add_in::{AddIn, Claims, FrameContext, with_add_in, with_host};
use crate::{Renderer, follow_ui, key_mods, map_event, map_mods};
use renderfi::{Input, Key, Modifiers, PointerButton, Ui};
use rf_inspector::Inspector;
use rf_platform as pf;
use rf_profiler::Profiler;
use rf_tool::{Mode, Tool};
use rf_util::time::Instant;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// A tool's own UI, drawn over the app's ([`Renderer::draw_frame`]).
pub use rf_tool::OverlayFrame;

/// The shortest time between two pictures of a tool's own window. Input
/// over it (hover) is drawn at most this often.
const WINDOW_FRAME: Duration = Duration::from_micros(16_667);

/// Which developer tools [`install_with`] puts in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tools {
    /// The profiler (Ctrl+Shift+P).
    pub profiler: bool,
    /// The inspector (Ctrl+Shift+I, Ctrl+Shift+C picks).
    pub inspector: bool,
    /// The layout editor (Ctrl+Shift+E). Its panel is the inspector's.
    pub editor: bool,
    /// The inspection protocol for outside tools (`rf-inspect`).
    pub protocol: Protocol,
}

impl Default for Tools {
    /// All of them; the protocol in debug builds only.
    fn default() -> Tools {
        Tools { profiler: true, inspector: true, editor: true, protocol: Protocol::LocalOnly }
    }
}

/// When the local socket of the inspection protocol opens. See the module
/// text. (The remote listener for an app on a phone has its own rule: the
/// build must have it, a debug build or the feature `remote-inspect`, and
/// `RF_INSPECT` must ask for it. [`Protocol::Off`] keeps that shut too.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Protocol {
    /// Never, and no remote listener either.
    Off,
    /// In a debug build, in debug and editor mode or when `RF_INSPECT` is
    /// set. Local only.
    #[default]
    LocalOnly,
    /// The same in a release build too. Only for an app that asks the user
    /// first (a command line flag, a setting): the protocol lets a client
    /// drive the app.
    LocalOnlyInRelease,
}

/// Put the profiler, the inspector, the layout editor and the inspection
/// protocol into the app's UI. Installing again replaces them.
pub fn install(ui: &mut Ui) {
    install_with(ui, Tools::default());
}

/// Put the developer tools that `tools` names into the app's UI, in place
/// of the ones it has.
pub fn install_with(ui: &mut Ui, tools: Tools) {
    crate::remove_add_in::<InspectorTool>(ui);
    crate::remove_add_in::<PairingBanner>(ui);
    crate::remove_add_in::<ProfilerTool>(ui);
    // (the inspector first: while it picks, the pointer is its own; the
    // profiler is drawn last, with the newest numbers on top)
    if tools.inspector || tools.editor || tools.protocol != Protocol::Off {
        let mut options = rf_inspector::Options::for_ui(ui);
        options.enabled = (tools.inspector || tools.editor) && rf_inspector::InspectEnv::read().panel();
        if !tools.inspector {
            (options.hotkey, options.pick_hotkey) = (None, None);
        }
        if !tools.editor {
            options.edit_hotkey = None;
            options.edit_at_start = false;
        }
        let banner = Rc::new(RefCell::new(String::new()));
        let inspector = InspectorTool { tool: ToolAddIn::new(Inspector::with_options(options)), protocol: tools.protocol, server: None, server_decided: false, banner: banner.clone(), told: String::new(), told_dial: String::new() };
        crate::add_in(ui, inspector);
        // the banner with the pairing code, only when a remote listener can come
        let env = rf_inspector::InspectEnv::read();
        if tools.protocol != Protocol::Off && (remote_options(&env).is_some() || connect_options(&env).is_some()) {
            crate::add_in(ui, PairingBanner { line: banner, shown: String::new(), own: None, lane: std::sync::Mutex::new(rf_trace::Lane::new("pairing banner", rf_trace::LaneKind::Tool)) });
        }
    }
    if tools.profiler {
        match Profiler::new(ui) {
            Ok(profiler) => crate::add_in(ui, ToolAddIn::new(profiler)),
            Err(e) => note!("profiler: {e}"),
        }
    }
    with_host(ui, |host, _| host.env_asked = true);
}

/// Run `f` with the profiler of the UI ([`install`]). `None` without one.
pub fn with_profiler<R>(ui: &mut Ui, f: impl FnOnce(&mut ProfilerTool, &mut Ui) -> R) -> Option<R> {
    with_add_in(ui, f)
}

/// Run `f` with the inspector of the UI ([`install`]). `None` without one.
pub fn with_inspector<R>(ui: &mut Ui, f: impl FnOnce(&mut InspectorTool, &mut Ui) -> R) -> Option<R> {
    with_add_in(ui, f)
}

/// The name tools show for the app (`rf-inspect list`). Default: the name
/// of the program file. Call it after [`install`].
pub fn set_app_name(ui: &mut Ui, name: &str) {
    with_inspector(ui, |i, _| i.tool.tool.agent.app = name.to_string());
}

/// Start or end the layout editor (an app's "Edit Layout" menu item;
/// Ctrl+Shift+E does the same). The app goes into editor mode: the pointer
/// in its window selects, resizes and moves elements, and the inspector's
/// panel has the palette, the properties and the diff with Save. Ending it
/// puts the app back into the mode it had.
pub fn set_editing(ui: &mut Ui, on: bool) {
    with_inspector(ui, |i, ui| i.tool.tool.set_editing(ui, on));
}

/// True while the layout editor is on.
pub fn is_editing(ui: &mut Ui) -> bool {
    with_inspector(ui, |i, _| i.tool.tool.is_editing()).unwrap_or(false)
}

/// Where the inspection protocol listens on this computer (its local
/// socket), when that is on.
pub fn endpoint(ui: &mut Ui) -> Option<rf_inspect::Endpoint> {
    with_inspector(ui, |i, _| i.endpoint().cloned()).flatten()
}

/// The remote listener, when it is on (`RF_INSPECT=remote` or `lan`, see
/// the module text): its address, the pairing code a new client needs,
/// and how many remote clients are attached. The app shows the same in
/// its banner and its log; an app with a debug menu of its own can show
/// it there.
pub fn pairing(ui: &mut Ui) -> Option<rf_inspect::Pairing> {
    with_inspector(ui, |i, _| i.pairing()).flatten()
}

/// The connection that the app dials (`RF_INSPECT=connect`, see the module
/// text): what it dials, whether a desktop tool is attached, and why the
/// last try failed. The app shows the same in its banner and its log.
pub fn dialing(ui: &mut Ui) -> Option<rf_inspect::Dialing> {
    with_inspector(ui, |i, _| i.dialing()).flatten()
}

/// The desktop tool that the environment asks the app to dial, when this
/// build has remote inspection: `RF_INSPECT=connect` with `RF_INSPECT_HOST`
/// and `RF_INSPECT_KEY`. A missing variable gives empty text: the server
/// says what is missing.
fn connect_options(env: &rf_inspector::InspectEnv) -> Option<rf_inspect::Connect> {
    if !rf_inspect::REMOTE_BUILT || env.off || !env.connect {
        return None;
    }
    let var = |name: &str| rf_util::env::text(name).unwrap_or_default();
    Some(rf_inspect::Connect { host: var("RF_INSPECT_HOST"), key: var("RF_INSPECT_KEY") })
}

/// The remote listener that the environment asks for, when this build has
/// one: `RF_INSPECT=remote` (the device's own 127.0.0.1, for a forwarded
/// USB port) or `lan` (one address of the local network: `RF_INSPECT_BIND`,
/// else the address of the default route). `RF_INSPECT_PORT` is the port.
fn remote_options(env: &rf_inspector::InspectEnv) -> Option<rf_inspect::Remote> {
    if !rf_inspect::REMOTE_BUILT || env.off || !(env.remote || env.lan) {
        return None;
    }
    let port = rf_util::env::number::<u16>("RF_INSPECT_PORT").unwrap_or(rf_inspect::pair::REMOTE_PORT);
    if !env.lan {
        return Some(rf_inspect::Remote::usb(port));
    }
    let named = rf_util::env::text("RF_INSPECT_BIND");
    let bind = match &named {
        Some(text) => text.parse().ok(),
        None => rf_inspect::Remote::lan_address(),
    };
    match bind {
        Some(bind) => Some(rf_inspect::Remote { bind, port }),
        None => {
            match named {
                Some(text) => note!("inspect: RF_INSPECT_BIND={text} is not an address; the remote listener is on 127.0.0.1 only"),
                None => note!("inspect: this device has no network address; the remote listener is on 127.0.0.1 only"),
            }
            Some(rf_inspect::Remote::usb(port))
        }
    }
}

// ---- no line at all: the environment -------------------------------------

thread_local! {
    /// [`set_env_for_tests`]: what this thread's apps see instead of the
    /// environment.
    static ENV_FOR_TESTS: Cell<Option<bool>> = const { Cell::new(None) };
}

/// For tests: make the apps of this thread behave as if `RF_TOOLS` asked
/// for the tools (`Some(true)`) or kept them out (`Some(false)`); `None`:
/// the environment again. Per thread, so tests that run at the same time
/// do not see each other's choice.
#[doc(hidden)]
pub fn set_env_for_tests(asks: Option<bool>) {
    ENV_FOR_TESTS.with(|e| e.set(asks));
}

/// `RF_TOOLS=1` (`0` keeps them out), `RF_MODE=debug` or `editor`.
fn env_asks() -> bool {
    if let Some(asks) = ENV_FOR_TESTS.with(Cell::get) {
        return asks;
    }
    static ASKS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ASKS.get_or_init(|| {
        match rf_util::env::flag("RF_TOOLS") {
            Some(on) => on,
            None => matches!(rf_util::env::choice("RF_MODE"), Some("debug" | "editor")),
        }
    })
}

/// At each frame of an app window ([`crate::FrameClock::begin`]): the
/// tools come in by themselves when the environment asks, once per UI.
pub(crate) fn auto_install(ui: &mut Ui) {
    if crate::add_in::has_host(ui) {
        let asked = with_host(ui, |host, _| std::mem::replace(&mut host.env_asked, true));
        if asked || !env_asks() || with_host(ui, |host, _| host.has::<ProfilerTool>() || host.has::<InspectorTool>()) {
            return;
        }
    } else if !env_asks() {
        return;
    }
    install(ui);
}

// ---- a tool as an add-in ---------------------------------------------------

/// A tool (`rf_tool::Tool`) as an add-in: the app's events, a turn per
/// loop, its picture over the app, and its own window, made and dropped
/// here as the tool moves. Any tool works: `rf_app::add_in(&mut ui,
/// ToolAddIn::new(my_tool))`.
pub struct ToolAddIn<T: Tool> {
    pub tool: T,
    /// How the own window opens: title, size, and (after it was open) its
    /// last size and place, so it comes back there.
    pub window_desc: pf::WindowDesc,
    window: Option<ToolWindow>,
    name: String,
    /// Where the tool's picture over the app was last laid out.
    area: Vec<renderfi::Rect>,
}

/// The profiler as an add-in ([`with_profiler`]).
pub type ProfilerTool = ToolAddIn<Profiler>;

impl<T: Tool> ToolAddIn<T> {
    pub fn new(tool: T) -> ToolAddIn<T> {
        let (title, width, height) = tool.window();
        let window_desc = pf::WindowDesc { title: title.into(), width, height, app_id: format!("renderfi.{}", title.to_lowercase()), ..Default::default() };
        ToolAddIn { tool, window_desc, window: None, name: title.to_lowercase(), area: Vec::new() }
    }

    /// The tool's own window, while it is open.
    pub fn window(&self) -> Option<&pf::Window> {
        self.window.as_ref().map(|w| &w.window)
    }

    /// The tool's own window: open or close it as the tool moves, and draw
    /// it. True when the app's window must draw again (no window could be
    /// made: the tool went back over the app).
    fn follow(&mut self, cx: &mut FrameContext) -> bool {
        let wanted = self.tool.is_open() && self.tool.mode() == Mode::Window;
        let mut moved = false;
        match (wanted, self.window.is_some()) {
            (true, false) => match cx.platform().map(|p| p.create_window(&self.window_desc)) {
                Some(Ok(window)) => {
                    let renderer = cx.renderer.for_tool_window(&window);
                    self.window = Some(ToolWindow { renderer, window, force: true, mods: Modifiers::default(), last_cursor: pf::CursorIcon::Default, last_draw: None, wait_until: None, clipboard: crate::ClipboardHost::new() });
                }
                failed => {
                    let why = match failed {
                        Some(Err(e)) => e.to_string(),
                        _ => "the window system is gone".into(),
                    };
                    note!("{}: no window of its own ({why}); it stays over the app", self.window_desc.title);
                    let _ = self.tool.set_mode(cx.ui, Mode::Overlay);
                    moved = true;
                }
            },
            // remember the size and place for the next one
            (false, true) => {
                if let Some(w) = self.window.take() {
                    let (width, height, _) = w.window.size();
                    (self.window_desc.width, self.window_desc.height) = (width, height);
                    self.window_desc.position = w.window.position().or(self.window_desc.position);
                }
            }
            _ => {}
        }
        if let Some(w) = &mut self.window {
            w.draw(&mut self.tool);
        }
        moved
    }
}

impl<T: Tool + 'static> AddIn for ToolAddIn<T> {
    fn name(&self) -> &str {
        &self.name
    }

    fn event(&mut self, ui: &mut Ui, input: &Input) -> bool {
        let used = self.tool.event(ui, input);
        // a tool over the app copies and pastes through the app's window:
        // its requests join the app UI's, which the app's window serves
        // (`AppWindow`, `ClipboardHost`); pasted text comes back to the
        // tool through `paste` while it takes the keys
        if used {
            for request in self.tool.take_clipboard_requests() {
                ui.push_clipboard_request(request);
            }
        }
        used
    }

    fn paste(&mut self, ui: &mut Ui, text: &str) -> bool {
        if !self.tool.takes_keys() {
            return false;
        }
        self.tool.insert_text(ui, text);
        true
    }

    fn claims(&self) -> Claims {
        Claims { keys: self.tool.hotkeys().into_iter().map(|h| (h.key, h.mods)).collect(), keyboard: self.tool.takes_keys(), pointer: self.tool.holds_pointer(), wheel: self.tool.holds_wheel(), areas: self.area.clone() }
    }

    fn windows(&self, out: &mut Vec<pf::WindowId>) {
        out.extend(self.window().map(pf::Window::id));
    }

    fn window_event(&mut self, ui: &mut Ui, event: &pf::Event) {
        if let Some(w) = &mut self.window {
            w.event(&mut self.tool, &mut self.window_desc, ui, event);
        }
    }

    fn frame(&mut self, cx: &mut FrameContext) -> bool {
        let redraw = self.tool.frame(cx.ui);
        let moved = self.follow(cx);
        // the parts of the window its picture covers (the boxes of its
        // UI's top elements, as last laid out)
        self.area.clear();
        if let Some(OverlayFrame { ui, .. }) = self.tool.overlay()
            && let Some(root) = ui.context().root()
        {
            let children = ui.context().tree().get(root).map(|n| n.children.clone()).unwrap_or_default();
            self.area.extend(children.into_iter().filter_map(|c| ui.screen_rect(c)));
        }
        moved || redraw
    }

    fn timeout(&self, ui: &Ui) -> Option<Duration> {
        let window = self.window.as_ref().and_then(|w| w.wait_until).map(|t| t.saturating_duration_since(Instant::now()));
        [self.tool.timeout(ui), window].into_iter().flatten().min()
    }

    fn overlay(&mut self) -> Option<OverlayFrame<'_>> {
        self.tool.overlay()
    }
}

// ---- the inspector and the protocol ----------------------------------------

/// The inspector and the socket of the inspection protocol, as an add-in
/// ([`with_inspector`]). `tool` is the inspector with its own window.
pub struct InspectorTool {
    pub tool: ToolAddIn<Inspector>,
    protocol: Protocol,
    /// The socket of the inspection protocol, when it is on.
    server: Option<rf_inspect::Server>,
    /// The server was started, or it was decided not to.
    server_decided: bool,
    /// The line of the pairing banner ([`PairingBanner`] shows it).
    banner: Rc<RefCell<String>>,
    /// The pairing code that was written to the log last.
    told: String,
    /// The state of the dialing that was written to the log last.
    told_dial: String,
}

impl InspectorTool {
    /// Where the inspection protocol listens, when it is on.
    pub fn endpoint(&self) -> Option<&rf_inspect::Endpoint> {
        // (a server with the remote listener alone has no endpoint file)
        self.server.as_ref().filter(|s| s.has_local()).map(|s| s.endpoint())
    }

    /// The inspector's own window, while it is open.
    pub fn window(&self) -> Option<&pf::Window> {
        self.tool.window()
    }

    /// The remote listener, when it is on: see [`pairing`].
    pub fn pairing(&self) -> Option<rf_inspect::Pairing> {
        self.server.as_ref().and_then(|s| s.pairing())
    }

    /// The connection that the app dials, when it does: see [`dialing`].
    pub fn dialing(&self) -> Option<rf_inspect::Dialing> {
        self.server.as_ref().and_then(|s| s.dialing())
    }

    /// Start the protocol's sockets when they should be on (see the module
    /// text). `RF_INSPECT=tcp` listens on TCP; `remote` and `lan` add the
    /// remote listener; `connect` dials the desktop tool.
    fn start_server(&mut self, cx: &mut FrameContext) {
        self.server_decided = true;
        let env = rf_inspector::InspectEnv::read();
        if self.protocol == Protocol::Off || env.off {
            return;
        }
        let local_allowed = match self.protocol {
            Protocol::Off => false,
            Protocol::LocalOnly => cfg!(debug_assertions),
            Protocol::LocalOnlyInRelease => true,
        };
        let (debug, mode) = (cx.ui.is_debug(), cx.ui.mode().name().to_string());
        let Some(platform) = cx.platform() else { return };
        let local = local_allowed && (env.asked || (debug && platform.backend() != pf::Backend::Headless));
        // (a build without the remote listener gives none here, whatever the variable says)
        let remote = remote_options(&env);
        let connect = connect_options(&env);
        if !local && remote.is_none() && connect.is_none() {
            return;
        }
        let options = rf_inspect::ServerOptions { app: self.tool.tool.agent.app.clone(), mode, dir: None, tcp: env.tcp, remote, connect, no_local: !local };
        match rf_inspect::Server::start(options) {
            Ok(server) => {
                let waker = platform.waker();
                server.set_waker(move || waker.wake());
                if server.has_local() {
                    let e = server.endpoint();
                    note!("inspect: {} (pid {}) can be inspected: rf-inspect --pid {} tree", e.app, e.pid, e.pid);
                }
                if let Some(why) = server.remote_error() {
                    note!("inspect: no remote inspection ({why})");
                }
                self.server = Some(server);
            }
            Err(e) => note!("inspect: the inspection protocol is off ({e})"),
        }
    }

    /// The pairing banner's line follows the remote listener: the address
    /// and the code while no remote client is attached, nothing while one
    /// is. A new code also goes to the log.
    fn follow_pairing(&mut self) {
        if let Some(d) = self.dialing() {
            return self.follow_dialing(&d);
        }
        let Some(p) = self.pairing() else { return };
        let line = if p.clients > 0 { String::new() } else { banner_line(&p) };
        if self.told != p.code {
            note!("inspect: remote inspection on {}, pairing code {}", p.address, rf_inspect::pair::code_text(&p.code));
            if !p.address.ip().is_loopback() {
                note!("inspect: the connection is not encrypted: use it on a network you trust, or use USB (RF_INSPECT=remote)");
            }
            self.told = p.code;
        }
        if *self.banner.borrow() != line {
            *self.banner.borrow_mut() = line;
        }
    }

    /// The banner and the log follow the connection that the app dials:
    /// what it dials and why it failed while no desktop tool is attached,
    /// nothing while one is.
    fn follow_dialing(&mut self, d: &rf_inspect::Dialing) {
        let state = match (&d.error, d.connected) {
            (_, true) => format!("inspect: the desktop tool at {} is attached", d.host),
            (Some(why), false) => format!("inspect: dialing {} for remote inspection: {why}", d.host),
            (None, false) => format!("inspect: dialing {} for remote inspection (RF_INSPECT=connect)", d.host),
        };
        if self.told_dial != state {
            note!("{state}");
            if !d.connected && self.told_dial.is_empty() && !d.host.starts_with("127.") && !d.host.starts_with("localhost") {
                note!("inspect: the connection is not encrypted: use it on a network you trust, or use USB");
            }
            self.told_dial = state;
        }
        let line = if d.connected { String::new() } else { dial_banner_line(d) };
        if *self.banner.borrow() != line {
            *self.banner.borrow_mut() = line;
        }
    }

    /// Answer what protocol clients asked. Input they sent goes to the
    /// app as events of its window: it takes the app's own path,
    /// shortcuts and handlers and all (the answer waits for it).
    fn serve(&mut self, cx: &mut FrameContext) {
        let Some(server) = &mut self.server else { return };
        let agent = &mut self.tool.tool.agent;
        server.serve(agent, cx.ui);
        let inputs = agent.take_inputs();
        if inputs.is_empty() {
            return;
        }
        let window = cx.window.id();
        for input in inputs {
            let injected = match unmap_input(window, &input) {
                Some(event) => cx.platform().map(|p| p.inject(event)).is_some(),
                None => false,
            };
            // (input the platform never sends this way goes to the UI)
            if !injected {
                let agent = &mut self.tool.tool.agent;
                if !agent.pick_event(cx.ui, &input) && !agent.edit_event(cx.ui, &input) {
                    drop(cx.ui.input(input));
                }
            }
        }
    }
}

impl AddIn for InspectorTool {
    fn name(&self) -> &str {
        "inspector"
    }
    fn event(&mut self, ui: &mut Ui, input: &Input) -> bool {
        self.tool.event(ui, input)
    }
    fn paste(&mut self, ui: &mut Ui, text: &str) -> bool {
        self.tool.paste(ui, text)
    }
    fn claims(&self) -> Claims {
        self.tool.claims()
    }
    fn windows(&self, out: &mut Vec<pf::WindowId>) {
        self.tool.windows(out);
    }
    fn window_event(&mut self, ui: &mut Ui, event: &pf::Event) {
        self.tool.window_event(ui, event);
    }
    fn frame(&mut self, cx: &mut FrameContext) -> bool {
        if !self.server_decided {
            self.start_server(cx);
        }
        self.serve(cx);
        self.follow_pairing();
        self.tool.frame(cx)
    }
    fn timeout(&self, ui: &Ui) -> Option<Duration> {
        let server = self.server.as_ref().and_then(|s| if self.tool.tool.agent.has_inputs() { Some(Duration::ZERO) } else { s.timeout() });
        // (a lock of the pairing ends by itself: the banner must follow)
        let lock = self.pairing().and_then(|p| p.locked);
        [self.tool.timeout(ui), server, lock].into_iter().flatten().min()
    }
    fn overlay(&mut self) -> Option<OverlayFrame<'_>> {
        self.tool.overlay()
    }
}

// ---- the pairing banner ------------------------------------------------------

/// The two lines of the pairing banner: the code first, then how to
/// connect. `127.0.0.1` is the phone's own address: only a port forwarded
/// over USB reaches it, so the banner names the script that forwards it.
fn banner_line(p: &rf_inspect::Pairing) -> String {
    let code = if p.locked.is_some() { "too many wrong codes: wait".to_string() } else { format!("code {}", rf_inspect::pair::code_text(&p.code)) };
    if p.address.ip().is_loopback() {
        let script = if cfg!(target_os = "ios") {
            "scripts/remote_ios.sh"
        } else if cfg!(target_os = "android") {
            "scripts/remote_android.sh"
        } else {
            "scripts/remote_ios.sh or remote_android.sh"
        };
        format!("Remote inspection over USB \u{b7} {code}\nOn the computer run {script}, then connect to {}", p.address)
    } else {
        format!("Remote inspection over Wi-Fi \u{b7} {code}\nConnect to {}", p.address)
    }
}

/// The two lines of the banner while the app dials and no desktop tool is
/// attached: what it dials, then why the last try failed.
fn dial_banner_line(d: &rf_inspect::Dialing) -> String {
    let why = d.error.as_deref().unwrap_or("waiting for rf-inspect-ui --listen on the computer");
    format!("Remote inspection \u{b7} dialing {}\n{why}", d.host)
}

const BANNER: &str = r##"<box style="flex-direction: column; align-items: center; width: 100%; height: 100%; padding-top: calc(env(safe-area-inset-top) + 8px); padding-right: calc(env(safe-area-inset-right) + 8px); padding-bottom: 8px; padding-left: calc(env(safe-area-inset-left) + 8px)">
  <box id="banner" style="flex-direction: column; align-items: center; max-width: 100%; padding: 4 12; border-radius: 8; background-color: #000000d8">
    <text id="pairing" style="color: #ffd866; font-size: 13; text-align: center">-</text>
    <text id="how" style="color: #ffffff; font-size: 12; text-align: center">-</text>
  </box>
</box>"##;

/// The small banner at the top of the app's window that shows the remote
/// listener's address and its pairing code while no remote client is
/// attached. It is a UI of its own, drawn over the app, and it takes no
/// input. It stays inside the window's safe area (`env(safe-area-inset-*)`,
/// set by the renderer for every tool over the app), so the status bar or
/// the Dynamic Island of a phone does not cover it; on a desktop the
/// insets are 0. It is only installed when the environment asks for a remote
/// listener and the build has one.
pub struct PairingBanner {
    /// The line to show, as the inspector add-in sets it ("": none).
    line: Rc<RefCell<String>>,
    /// The line on show.
    shown: String,
    /// The banner's own UI and its two lines.
    own: Option<(Ui, [renderfi::NodeId; 2])>,
    lane: std::sync::Mutex<rf_trace::Lane>,
}

impl PairingBanner {
    /// The line on show ("" while the banner is hidden).
    pub fn text(&self) -> &str {
        &self.shown
    }

    /// Where the banner's box is in the window (logical pixels), as it was
    /// drawn last. `None` while it is hidden or before it was drawn.
    pub fn rect(&self) -> Option<renderfi::Rect> {
        if self.shown.is_empty() {
            return None;
        }
        let (ui, _) = self.own.as_ref()?;
        ui.screen_rect(ui.find("banner")?)
    }
}

impl AddIn for PairingBanner {
    fn name(&self) -> &str {
        "pairing banner"
    }

    fn frame(&mut self, cx: &mut FrameContext) -> bool {
        if *self.line.borrow() == self.shown {
            return false;
        }
        self.shown.clone_from(&self.line.borrow());
        if self.own.is_none() && !self.shown.is_empty() {
            let mut ui = rf_tool::own_ui(cx.ui);
            self.own = ui.load_markup(BANNER).ok().and_then(|root| {
                ui.set_root(root).ok()?;
                let lines = [ui.find("pairing")?, ui.find("how")?];
                Some((ui, lines))
            });
        }
        if let Some((ui, lines)) = &mut self.own {
            if ui.fonts().len() != cx.ui.fonts().len() {
                rf_tool::share_fonts(ui, cx.ui);
            }
            let (first, second) = self.shown.split_once('\n').unwrap_or((self.shown.as_str(), ""));
            let _ = ui.set(lines[0], "text", first);
            let _ = ui.set(lines[1], "text", second);
        }
        true
    }

    fn overlay(&mut self) -> Option<OverlayFrame<'_>> {
        if self.shown.is_empty() {
            return None;
        }
        let (ui, _) = self.own.as_mut()?;
        Some(OverlayFrame { ui, lane: self.lane.lock().unwrap_or_else(|e| e.into_inner()) })
    }
}

/// The platform event that makes the app see `input` (what
/// [`map_event`] turns back into it). `None` for input the platform never
/// sends this way (drops from other apps).
fn unmap_input(window: pf::WindowId, input: &Input) -> Option<pf::Event> {
    let mods = |m: Modifiers| pf::Modifiers { shift: m.shift, ctrl: m.ctrl, alt: m.alt, logo: m.logo };
    let button = |b: PointerButton| match b {
        PointerButton::Primary => pf::MouseButton::Left,
        PointerButton::Secondary => pf::MouseButton::Right,
        PointerButton::Middle => pf::MouseButton::Middle,
        PointerButton::Other(n) => pf::MouseButton::Other(n),
    };
    Some(match input {
        Input::PointerMove { x, y } => pf::Event::PointerMoved { window, x: *x, y: *y },
        Input::PointerLeave => pf::Event::PointerLeft { window },
        Input::PointerDown { x, y, button: b, mods: m } => pf::Event::PointerButton { window, x: *x, y: *y, button: button(*b), pressed: true, mods: mods(*m) },
        Input::PointerUp { x, y, button: b } => pf::Event::PointerButton { window, x: *x, y: *y, button: button(*b), pressed: false, mods: pf::Modifiers::default() },
        Input::Wheel { dx, dy } => pf::Event::Wheel { window, dx: *dx, dy: *dy, mods: pf::Modifiers::default(), source: pf::WheelSource::Touchpad },
        Input::Key { key, pressed, mods: m } => {
            let key = match key {
                Key::Char(' ') => pf::Key::Space,
                Key::Char(c) => pf::Key::Char(*c),
                Key::Enter => pf::Key::Enter,
                Key::Tab => pf::Key::Tab,
                Key::Backspace => pf::Key::Backspace,
                Key::Delete => pf::Key::Delete,
                Key::Escape => pf::Key::Escape,
                Key::Left => pf::Key::Left,
                Key::Right => pf::Key::Right,
                Key::Up => pf::Key::Up,
                Key::Down => pf::Key::Down,
                Key::Home => pf::Key::Home,
                Key::End => pf::Key::End,
                Key::PageUp => pf::Key::PageUp,
                Key::PageDown => pf::Key::PageDown,
                Key::Insert => pf::Key::Insert,
                Key::F(n) => pf::Key::F(*n),
                Key::Other(n) => pf::Key::Unknown(*n),
            };
            pf::Event::Key { window, key, pressed: *pressed, repeat: false, mods: mods(*m) }
        }
        Input::Text(text) => pf::Event::Text { window, text: text.clone() },
        Input::ImePreedit(text) => pf::Event::ImePreedit { window, text: text.clone(), cursor: None },
        Input::ImeFinish => pf::Event::ImeFinish { window },
        _ => return None,
    })
}

// ---- a tool's own window ----------------------------------------------------

/// A tool's own window.
struct ToolWindow {
    /// Declared before the window, so it is dropped (and its GPU surface
    /// freed) first.
    renderer: Renderer,
    window: pf::Window,
    /// Draw at the next chance even if the picture did not change.
    force: bool,
    /// The modifiers held over the window.
    mods: Modifiers,
    last_cursor: pf::CursorIcon,
    last_draw: Option<Instant>,
    /// A picture waits for the frame time to pass.
    wait_until: Option<Instant>,
    /// Copy and paste in the tool's text fields.
    clipboard: crate::ClipboardHost,
}

impl ToolWindow {
    /// An event of this window: all of it is the tool's. Closing the
    /// window closes the tool.
    fn event(&mut self, tool: &mut dyn Tool, desc: &mut pf::WindowDesc, ui: &mut Ui, event: &pf::Event) {
        match event {
            pf::Event::CloseRequested { .. } => tool.close(ui),
            pf::Event::Resized { width, height, .. } => {
                (desc.width, desc.height) = (*width, *height);
                self.force = true;
            }
            pf::Event::RedrawRequested { .. } => self.force = true,
            pf::Event::Clipboard { text: Some(text), .. } => tool.insert_text(ui, text),
            pf::Event::Key { key, pressed, mods, .. } => {
                self.mods = key_mods(key, *pressed, *mods);
                if let Some(input) = map_event(event) {
                    tool.window_event(ui, &input, self.mods);
                }
            }
            _ => {
                if let pf::Event::PointerButton { mods, .. } | pf::Event::Wheel { mods, .. } = event {
                    self.mods = map_mods(*mods);
                }
                if let Some(input) = map_event(event) {
                    tool.window_event(ui, &input, self.mods);
                }
            }
        }
        // copy, cut and paste in the tool's text fields
        for request in tool.take_clipboard_requests() {
            self.clipboard.request(&mut self.window, request);
        }
    }

    /// Draw the window when the tool's picture changed (or it was resized
    /// or exposed), at most once per [`WINDOW_FRAME`]. All of it is the
    /// tool's work: on its lane, and with no frame mark.
    fn draw(&mut self, tool: &mut dyn Tool) {
        if !self.window.is_ready() {
            return;
        }
        let now = Instant::now();
        if let Some(next) = self.last_draw.map(|t| t + WINDOW_FRAME).filter(|next| now < *next && !self.force) {
            self.wait_until = Some(next);
            return;
        }
        self.wait_until = None;
        let (pw, ph) = self.window.physical_size();
        let scale = self.window.scale();
        let Some(rf_tool::OverlayFrame { ui, mut lane }) = tool.window_frame(pw as f32 / scale, ph as f32 / scale, self.force) else { return };
        self.force = false;
        self.last_draw = Some(now);
        let _lane = lane.enter();
        rf_trace::zone!("tool.window");
        if let Err(e) = self.renderer.draw_frame(ui, Vec::new(), &mut self.window, pw, ph, scale) {
            note!("tool window: render failed: {e}");
        }
        if pf::log_enabled() {
            self.log_draw(ui, pw, ph, scale);
        }
        follow_ui(ui, &mut self.window, &mut self.last_cursor, 1.0);
    }

    /// `RF_PLATFORM_LOG=1`: one line per picture of the window, to find
    /// out why it shows only a part: the window's size, the frame's size,
    /// the size the tool's UI was laid out at, and the boxes that were
    /// presented (CPU) or the renderer.
    fn log_draw(&self, ui: &Ui, pw: u32, ph: u32, scale: f32) {
        let (w, h, _) = self.window.size();
        let root = ui.context().root().and_then(|r| ui.screen_rect(r)).map_or("none".to_string(), |r| format!("{}x{} at {},{}", r.width, r.height, r.x, r.y));
        let presented = match self.renderer.damage() {
            Some(boxes) => format!("boxes {:?}", boxes.iter().map(|b| (b.x0, b.y0, b.width(), b.height())).collect::<Vec<_>>()),
            None => self.renderer.name(),
        };
        note!("[rf-app] tool window {}: {w}x{h} logical, scale {scale}, frame {pw}x{ph}, ui root {root}, presented: {presented}", self.window.id().0);
    }
}
