//! [`ToolHost`]: the developer tools of an app (the profiler, the
//! inspector and the inspection protocol), in all their places, with a
//! few lines in the app's loop.

use crate::{Renderer, follow_ui, key_mods, map_event, map_mods};
use renderfi::{Input, Key, Modifiers, PointerButton, Ui};
use rf_inspector::Inspector;
use rf_platform as pf;
use rf_profiler::{Options, Profiler};
use rf_tool::{Mode, Tool};
use rf_util::time::Instant;
use std::time::Duration;

/// A tool's own UI, drawn over the app's ([`Renderer::draw_frame`]).
pub use rf_tool::OverlayFrame;

/// The shortest time between two pictures of a tool's own window. Input
/// over it (hover) is drawn at most this often.
const WINDOW_FRAME: Duration = Duration::from_micros(16_667);

/// The developer tools of an app's main window: the profiler
/// (Ctrl+Shift+P), the inspector (Ctrl+Shift+C picks an element,
/// Ctrl+Shift+I shows and hides it), the layout editor (Ctrl+Shift+E,
/// [`ToolHost::set_editing`]) and the inspection protocol for outside
/// tools such as `rf-inspect`. Each tool is shown over the
/// window, in a panel of the app, or in a top-level window of its own
/// ([`Mode`]); the own windows share the app's GPU device and fonts and
/// are made and dropped here as a tool moves. In the app's loop:
///
/// ```no_run
/// # let mut platform = rf_platform::Platform::headless();
/// # let mut window = platform.create_window(&Default::default()).unwrap();
/// # let mut renderer = rf_app::Renderer::new(&window);
/// # let mut ui = renderfi::Ui::new();
/// let mut tools = rf_app::ToolHost::new(&mut ui).unwrap();
/// loop {
///     let timeout = tools.timeout(&ui); // (and the app's own)
///     // (input that tools sent goes through the app like the user's)
///     for event in tools.events(&window, platform.wait_events(timeout)) {
///         if tools.event(&mut ui, &event) {
///             continue; // a tool's: a shortcut, its window, input over it
///         }
///         // ... the app's own events ...
///     }
///     let changed = tools.frame(&mut platform, &renderer, &mut ui);
///     if changed || ui.needs_render(800.0, 600.0) {
///         let ((pw, ph), scale) = (window.physical_size(), window.scale());
///         tools.draw(&mut renderer, &mut ui, &mut window, pw, ph, scale).unwrap();
///     }
/// #   break;
/// }
/// ```
///
/// A panel needs the app's layout: the app mounts the tool
/// ([`Tool::mount`]) and takes [`Tool::take_request`].
///
/// **When it is on.** The profiler is always there (closed, it costs one
/// branch per call). The inspector and the protocol's socket are on in
/// debug and editor mode (`Ui::mode`: `RF_MODE`, or a debug build) and
/// when `RF_INSPECT` is set; `RF_INSPECT=0` keeps them off. Off, there is
/// no socket, no thread and no file, and each call here is a branch.
///
/// **Release builds.** The socket lets a client read the UI and click and
/// type in it. A release build never opens it because of the environment
/// alone: the app must also say so in code ([`ToolHost::allow_inspection`]),
/// for example behind a setting of its own.
///
/// **Measurement.** A tool over the app or in its own window is a UI of
/// its own: its style, layout, drawing and present run on the tool's
/// trace lane ("profiler", "inspector"), with no frame mark; its GPU time
/// goes to "GPU tools" ([`Renderer::for_tool_window`]). An own window's
/// present never waits for the display, and it draws only when its
/// picture changes, at most 60 times a second.
pub struct ToolHost {
    pub profiler: Profiler,
    pub inspector: Inspector,
    /// The own windows of the profiler and of the inspector, while open.
    windows: [Option<ToolWindow>; 2],
    /// How the profiler's own window opens: title, size, and (after it was
    /// open) its last size and place, so it comes back there.
    pub window_desc: pf::WindowDesc,
    /// The same for the inspector's own window.
    pub inspector_window_desc: pf::WindowDesc,
    /// The socket of the inspection protocol, when it is on.
    server: Option<rf_inspect::Server>,
    /// The server was started, or it was decided not to.
    server_decided: bool,
    /// A release build may open the socket (`allow_inspection`).
    release_inspection: bool,
    /// The app passes its events through [`ToolHost::events`].
    injects: bool,
}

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

/// The first window description of a tool ([`Tool::window`]).
fn window_desc(tool: &dyn Tool) -> pf::WindowDesc {
    let (title, width, height) = tool.window();
    pf::WindowDesc { title: title.into(), width, height, app_id: format!("renderfi.{}", title.to_lowercase()), ..Default::default() }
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
        _ => return None,
    })
}

/// Give an event of the app's window to a tool before the app uses it.
/// True when the tool used the event: its shortcut, pointer input over it,
/// keys after a click into it.
pub(crate) fn tool_event(tool: &mut dyn Tool, ui: &mut Ui, event: &pf::Event) -> bool {
    // the wheel has no modifiers of its own in the UI: Ctrl+wheel zooms the flame chart
    if let pf::Event::Wheel { mods, .. } = event {
        ui.set_modifiers(map_mods(*mods));
    }
    match (map_event(event), event) {
        (Some(input), _) => tool.event(ui, &input),
        (None, pf::Event::Clipboard { text: Some(text), .. }) if tool.takes_keys() => {
            tool.insert_text(ui, text);
            true
        }
        // keys the UI has no name for (Shift alone) are the tool's too while it has the keys
        (None, pf::Event::Key { .. } | pf::Event::Clipboard { .. }) => tool.takes_keys(),
        (None, _) => false,
    }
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
            eprintln!("tool window: render failed: {e}");
        }
        if pf::log_enabled() {
            self.log_draw(ui, pw, ph, scale);
        }
        follow_ui(ui, &mut self.window, &mut self.last_cursor);
    }
}

impl ToolWindow {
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
        eprintln!("[rf-app] tool window {}: {w}x{h} logical, scale {scale}, frame {pw}x{ph}, ui root {root}, presented: {presented}", self.window.id().0);
    }
}

/// Open or close a tool's own window as the tool moves, and draw it.
/// Returns true when the app's window must be drawn again (no window
/// could be made: the tool went back over the app).
fn follow_tool(slot: &mut Option<ToolWindow>, tool: &mut dyn Tool, desc: &mut pf::WindowDesc, platform: &mut pf::Platform, main: &Renderer, ui: &mut Ui) -> bool {
    let wanted = tool.is_open() && tool.mode() == Mode::Window;
    let mut moved = false;
    match (wanted, slot.is_some()) {
        (true, false) => match platform.create_window(desc) {
            Ok(window) => {
                let renderer = main.for_tool_window(&window);
                *slot = Some(ToolWindow { renderer, window, force: true, mods: Modifiers::default(), last_cursor: pf::CursorIcon::Default, last_draw: None, wait_until: None, clipboard: crate::ClipboardHost::new() });
            }
            Err(e) => {
                eprintln!("{}: no window of its own ({e}); it stays over the app", desc.title);
                let _ = tool.set_mode(ui, Mode::Overlay);
                moved = true;
            }
        },
        // remember the size and place for the next one
        (false, true) => {
            if let Some(w) = slot.take() {
                let (width, height, _) = w.window.size();
                (desc.width, desc.height) = (width, height);
                desc.position = w.window.position().or(desc.position);
            }
        }
        _ => {}
    }
    if let Some(w) = slot {
        w.draw(tool);
    }
    moved
}

impl ToolHost {
    /// The tools with their default options (`RF_PROFILE`, `RF_MODE`,
    /// `RF_INSPECT` and `RF_INSPECTOR` set some).
    pub fn new(ui: &mut Ui) -> Result<ToolHost, renderfi::Error> {
        ToolHost::with_options(ui, Options::default())
    }

    /// The tools, with these options for the profiler.
    pub fn with_options(ui: &mut Ui, options: Options) -> Result<ToolHost, renderfi::Error> {
        let (profiler, inspector) = (Profiler::with_options(ui, options)?, Inspector::new(ui));
        let (window_desc, inspector_window_desc) = (window_desc(&profiler), window_desc(&inspector));
        Ok(ToolHost { profiler, inspector, windows: [None, None], window_desc, inspector_window_desc, server: None, server_decided: false, release_inspection: false, injects: false })
    }

    /// The name tools show for the app (`rf-inspect list`). Default: the
    /// name of the program file.
    pub fn set_app_name(&mut self, name: &str) {
        self.inspector.agent.app = name.to_string();
    }

    /// Start or end the layout editor (an app's "Edit Layout" menu item;
    /// Ctrl+Shift+E does the same). The app goes into editor mode: the
    /// pointer in its window selects, resizes and moves elements, and the
    /// inspector's panel has the palette, the properties and the diff with
    /// Save. Ending it puts the app back into the mode it had.
    pub fn set_editing(&mut self, ui: &mut Ui, on: bool) {
        self.inspector.set_editing(ui, on);
    }

    /// True while the layout editor is on.
    pub fn is_editing(&self) -> bool {
        self.inspector.is_editing()
    }

    /// The profiler's own window, while it is open.
    pub fn window(&self) -> Option<&pf::Window> {
        self.windows[0].as_ref().map(|w| &w.window)
    }

    /// The inspector's own window, while it is open.
    pub fn inspector_window(&self) -> Option<&pf::Window> {
        self.windows[1].as_ref().map(|w| &w.window)
    }

    /// Where the inspection protocol listens, when it is on.
    pub fn endpoint(&self) -> Option<&rf_inspect::Endpoint> {
        self.server.as_ref().map(|s| s.endpoint())
    }

    /// The events of a turn of the loop, with the input that tools sent
    /// through the protocol (`rf-inspect click ...`) added as events of
    /// `window`: so it takes the app's own path, shortcuts and all.
    /// Without this call such input goes straight to the UI, and the
    /// app's handlers for its actions do not run.
    pub fn events(&mut self, window: &pf::Window, mut events: Vec<pf::Event>) -> Vec<pf::Event> {
        self.injects = true;
        if self.server.is_some() {
            events.extend(self.inspector.agent.take_inputs().iter().filter_map(|i| unmap_input(window.id(), i)));
        }
        events
    }

    /// Give a window event to the tools before the app uses it. True when
    /// it was a tool's: any event of a tool's own window (closing it
    /// closes the tool), a shortcut, a pick of the inspector, or input for
    /// a tool over the app.
    pub fn event(&mut self, ui: &mut Ui, event: &pf::Event) -> bool {
        let id = event.window();
        if let Some(w) = self.windows[0].as_mut().filter(|w| w.window.id() == id) {
            w.event(&mut self.profiler, &mut self.window_desc, ui, event);
            return true;
        }
        if let Some(w) = self.windows[1].as_mut().filter(|w| w.window.id() == id) {
            w.event(&mut self.inspector, &mut self.inspector_window_desc, ui, event);
            return true;
        }
        // (the inspector first: while it picks, the pointer is its own)
        let used = tool_event(&mut self.inspector, ui, event) || tool_event(&mut self.profiler, ui, event);
        // a tool over the app copies and pastes through the app's window:
        // its requests join the app UI's, which the app's window serves
        // (`AppWindow`, `ClipboardHost`); pasted text comes back to the
        // tool while it takes the keys
        if used {
            for request in self.inspector.take_clipboard_requests().into_iter().chain(self.profiler.take_clipboard_requests()) {
                ui.push_clipboard_request(request);
            }
        }
        used
    }

    /// Let a release build open the protocol's socket when the mode or
    /// `RF_INSPECT` ask for it (debug builds always may). Call it before
    /// the first [`ToolHost::frame`]. Without it a release build has no
    /// socket whatever the environment says: the protocol lets a client
    /// read and drive the app, and an environment variable must not be
    /// enough to turn that on in a shipped app.
    pub fn allow_inspection(&mut self, allow: bool) {
        self.release_inspection = allow;
    }

    /// Start the protocol's socket when it should be on: in debug and
    /// editor mode (not on the headless backend, where tests run), or when
    /// `RF_INSPECT` is set. `RF_INSPECT=0` keeps it off, `RF_INSPECT=tcp`
    /// listens on TCP. A release build also needs [`ToolHost::allow_inspection`].
    fn start_server(&mut self, platform: &pf::Platform, ui: &Ui) {
        self.server_decided = true;
        if !cfg!(debug_assertions) && !self.release_inspection {
            return;
        }
        let env = std::env::var("RF_INSPECT").unwrap_or_default();
        let on = match env.as_str() {
            "0" => false,
            "" => ui.is_debug() && platform.backend() != pf::Backend::Headless,
            _ => true,
        };
        if !on {
            return;
        }
        let options = rf_inspect::ServerOptions { app: self.inspector.agent.app.clone(), mode: ui.mode().name().into(), dir: None, tcp: env == "tcp" };
        match rf_inspect::Server::start(options) {
            Ok(server) => {
                let waker = platform.waker();
                server.set_waker(move || waker.wake());
                eprintln!("inspect: {} (pid {}) can be inspected: rf-inspect --pid {} tree", server.endpoint().app, server.endpoint().pid, server.endpoint().pid);
                self.server = Some(server);
            }
            Err(e) => eprintln!("inspect: the inspection protocol is off ({e})"),
        }
    }

    /// Once per turn of the app's loop, after the events and before the
    /// app decides to draw: answers what protocol clients asked, brings
    /// the tools up to date, opens or closes their own windows as they
    /// move, and draws those windows when their pictures changed. `main`
    /// is the app window's renderer (the own windows share its GPU
    /// device). Returns true when the app's window must be drawn again.
    pub fn frame(&mut self, platform: &mut pf::Platform, main: &Renderer, ui: &mut Ui) -> bool {
        if !self.server_decided {
            self.start_server(platform, ui);
        }
        if let Some(server) = &mut self.server {
            let agent = &mut self.inspector.agent;
            // an app that does not pass its events through `events`: the input goes to the UI directly
            if !self.injects {
                for input in agent.take_inputs() {
                    if !agent.pick_event(ui, &input) && !agent.edit_event(ui, &input) {
                        drop(ui.input(input));
                    }
                }
            }
            server.serve(agent, ui);
        }
        let mut redraw = self.profiler.frame(ui);
        redraw |= self.inspector.frame(ui);
        redraw |= follow_tool(&mut self.windows[0], &mut self.profiler, &mut self.window_desc, platform, main, ui);
        redraw |= follow_tool(&mut self.windows[1], &mut self.inspector, &mut self.inspector_window_desc, platform, main, ui);
        redraw
    }

    /// How long the app's loop may sleep for the tools: the profiler's
    /// next look for records, a change the inspector waits to show, a
    /// picture of an own window that waits for its frame time, or a
    /// protocol client that waits for an answer.
    pub fn timeout(&self, ui: &Ui) -> Option<Duration> {
        let window = |w: &Option<ToolWindow>| w.as_ref().and_then(|w| w.wait_until).map(|t| t.saturating_duration_since(Instant::now()));
        let server = self.server.as_ref().and_then(|s| if self.inspector.agent.has_inputs() { Some(Duration::ZERO) } else { s.timeout() });
        [self.profiler.timeout(ui), self.inspector.timeout(ui), window(&self.windows[0]), window(&self.windows[1]), server].into_iter().flatten().min()
    }

    /// Draw the app's frame with the tools that are open over the app on
    /// top ([`Renderer::draw_frame`]). For the profiler this is the end of
    /// a frame.
    pub fn draw(&mut self, renderer: &mut Renderer, ui: &mut Ui, window: &mut pf::Window, pw: u32, ph: u32, scale: f32) -> Result<(), String> {
        let drawn = {
            rf_trace::zone!("app.draw");
            // (the profiler is drawn last: it shows the newest numbers on top)
            let overlays = [self.inspector.overlay(), self.profiler.overlay()].into_iter().flatten().collect();
            renderer.draw_frame(ui, overlays, window, pw, ph, scale)
        };
        rf_trace::frame_mark();
        drawn
    }
}
