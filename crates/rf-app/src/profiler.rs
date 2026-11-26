//! [`ProfilerHost`]: the profiler (rf-profiler) in an app, in all three of
//! its places, with a few lines in the app's loop.

use crate::{Renderer, follow_ui, key_mods, map_event, map_mods, profiler_event};
use renderfi::{Modifiers, Ui};
use rf_platform as pf;
use rf_profiler::{Mode, Options, Profiler};
use std::time::{Duration, Instant};

/// The shortest time between two pictures of the profiler's own window.
/// Input over it (hover) is drawn at most this often; the live view
/// refreshes ten times a second anyway.
const WINDOW_FRAME: Duration = Duration::from_micros(16_667);

/// The profiler of an app's main window, in any of its three places
/// ([`Mode`]): over the window, in a panel of the app, or in its own
/// top-level window. The own window shares the app's GPU device and fonts,
/// has its own swapchain, and is made and dropped here as the viewer
/// moves. In the app's loop:
///
/// ```no_run
/// # let mut platform = rf_platform::Platform::headless();
/// # let mut window = platform.create_window(&Default::default()).unwrap();
/// # let mut renderer = rf_app::Renderer::new(&window);
/// # let mut ui = renderfi::Ui::new();
/// let mut profiler = rf_app::ProfilerHost::new(&mut ui).unwrap();
/// loop {
///     let timeout = profiler.timeout(&ui); // (and the app's own)
///     for event in platform.wait_events(timeout) {
///         if profiler.event(&mut ui, &event) {
///             continue; // the profiler's: its shortcut, its window, input over it
///         }
///         // ... the app's own events ...
///     }
///     let changed = profiler.frame(&mut platform, &renderer, &mut ui);
///     if changed || ui.needs_render(800.0, 600.0) {
///         let ((pw, ph), scale) = (window.physical_size(), window.scale());
///         profiler.draw(&mut renderer, &mut ui, &mut window, pw, ph, scale).unwrap();
///     }
/// #   break;
/// }
/// ```
///
/// A panel needs the app's layout: the app mounts it
/// (`profiler.profiler.mount`) and takes [`Profiler::take_request`].
///
/// **Measurement.** In its own window the viewer's frames are not the
/// app's: its style, layout, drawing and present run on the profiler's
/// lane ("profiler"), with no frame mark; its GPU time goes to "GPU tools"
/// ([`Renderer::for_tool_window`]). Its present never waits for the
/// display, and it draws only when its picture changes: ten times a second
/// while live, never while paused, and input over it at most 60 times a
/// second.
pub struct ProfilerHost {
    pub profiler: Profiler,
    /// The own window, while the viewer is open in it.
    window: Option<ToolWindow>,
    /// How the own window opens: title, size, and (after it was open) its
    /// last size and place, so it comes back there for the session.
    pub window_desc: pf::WindowDesc,
}

/// The profiler's own window.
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
}

impl ProfilerHost {
    /// A profiler with the default options (`RF_PROFILE` sets some).
    pub fn new(ui: &mut Ui) -> Result<ProfilerHost, renderfi::Error> {
        ProfilerHost::with_options(ui, Options::default())
    }

    pub fn with_options(ui: &mut Ui, options: Options) -> Result<ProfilerHost, renderfi::Error> {
        let window_desc = pf::WindowDesc { title: "Profiler".into(), width: 1200, height: 720, app_id: "renderfi.profiler".into(), ..Default::default() };
        Ok(ProfilerHost { profiler: Profiler::with_options(ui, options)?, window: None, window_desc })
    }

    /// The profiler's own window, while it is open.
    pub fn window(&self) -> Option<&pf::Window> {
        self.window.as_ref().map(|w| &w.window)
    }

    /// Give a window event to the profiler before the app uses it. True
    /// when it was the profiler's: any event of its own window (closing it
    /// closes the viewer), its shortcut, or input for the viewer over the
    /// app ([`profiler_event`]).
    pub fn event(&mut self, ui: &mut Ui, event: &pf::Event) -> bool {
        let Some(w) = self.window.as_mut().filter(|w| event.window() == w.window.id()) else {
            return profiler_event(&mut self.profiler, ui, event);
        };
        let p = &mut self.profiler;
        match event {
            pf::Event::CloseRequested { .. } => p.close(ui),
            pf::Event::Resized { width, height, .. } => {
                (self.window_desc.width, self.window_desc.height) = (*width, *height);
                w.force = true;
            }
            pf::Event::RedrawRequested { .. } => w.force = true,
            pf::Event::Clipboard { text: Some(text), .. } => p.insert_text(text),
            pf::Event::Key { key, pressed, mods, .. } => {
                w.mods = key_mods(key, *pressed, *mods);
                // paste into the filter box
                let editing = p.ui().is_some_and(|own| own.editing().is_some());
                if *pressed && mods.command() && *key == pf::Key::Char('v') && editing {
                    w.window.request_clipboard();
                }
                if let Some(input) = map_event(event) {
                    p.window_event(&input, w.mods);
                }
            }
            _ => {
                if let pf::Event::PointerButton { mods, .. } | pf::Event::Wheel { mods, .. } = event {
                    w.mods = map_mods(*mods);
                }
                if let Some(input) = map_event(event) {
                    p.window_event(&input, w.mods);
                }
            }
        }
        true
    }

    /// Once per turn of the app's loop, after the events and before the
    /// app decides to draw: brings the viewer up to date
    /// ([`Profiler::frame`]), opens or closes its own window as the viewer
    /// moves, and draws that window when its picture changed. `main` is the
    /// app window's renderer (the own window shares its GPU device).
    /// Returns true when the app's window must be drawn again.
    pub fn frame(&mut self, platform: &mut pf::Platform, main: &Renderer, ui: &mut Ui) -> bool {
        let redraw = self.profiler.frame(ui);
        let wanted = self.profiler.is_open() && self.profiler.mode() == Mode::Window;
        let mut moved = false;
        match (wanted, self.window.is_some()) {
            // a window that cannot be made: the viewer went back over the app
            (true, false) => moved = !self.open_window(platform, main, ui),
            (false, true) => self.close_window(),
            _ => {}
        }
        self.draw_window();
        redraw || moved
    }

    /// How long the app's loop may sleep for the profiler: the live view's
    /// next look for records, or a picture of the own window that waits
    /// for its frame time.
    pub fn timeout(&self, ui: &Ui) -> Option<Duration> {
        let wait = self.window.as_ref().and_then(|w| w.wait_until).map(|t| t.saturating_duration_since(Instant::now()));
        [self.profiler.timeout(ui), wait].into_iter().flatten().min()
    }

    /// Draw the app's frame with the viewer on top while it is over the
    /// app ([`Renderer::draw_profiled`]).
    pub fn draw(&mut self, renderer: &mut Renderer, ui: &mut Ui, window: &mut pf::Window, pw: u32, ph: u32, scale: f32) -> Result<(), String> {
        renderer.draw_profiled(ui, &mut self.profiler, window, pw, ph, scale)
    }

    /// Make the own window. False when the system has none to give: then
    /// the viewer moves over the app.
    fn open_window(&mut self, platform: &mut pf::Platform, main: &Renderer, ui: &mut Ui) -> bool {
        match platform.create_window(&self.window_desc) {
            Ok(window) => {
                let renderer = main.for_tool_window(&window);
                self.window = Some(ToolWindow {
                    renderer,
                    window,
                    force: true,
                    mods: Modifiers::default(),
                    last_cursor: pf::CursorIcon::Default,
                    last_draw: None,
                    wait_until: None,
                });
                true
            }
            Err(e) => {
                eprintln!("profiler: no window of its own ({e}); it stays over the app");
                let _ = self.profiler.set_mode(ui, Mode::Overlay);
                false
            }
        }
    }

    /// Drop the own window and remember its size and place for the next one.
    fn close_window(&mut self) {
        if let Some(w) = self.window.take() {
            let (width, height, _) = w.window.size();
            (self.window_desc.width, self.window_desc.height) = (width, height);
            self.window_desc.position = w.window.position().or(self.window_desc.position);
        }
    }

    /// Draw the own window when its picture changed (or it was resized or
    /// exposed), at most once per [`WINDOW_FRAME`]. All of it is the
    /// profiler's work: on its lane, and with no frame mark.
    fn draw_window(&mut self) {
        let Some(w) = self.window.as_mut() else { return };
        if !w.window.is_ready() {
            return;
        }
        let now = Instant::now();
        if let Some(next) = w.last_draw.map(|t| t + WINDOW_FRAME).filter(|next| now < *next && !w.force) {
            w.wait_until = Some(next);
            return;
        }
        w.wait_until = None;
        let (pw, ph) = w.window.physical_size();
        let scale = w.window.scale();
        let Some(rf_profiler::OverlayFrame { ui, mut lane }) = self.profiler.window_frame(pw as f32 / scale, ph as f32 / scale, w.force) else { return };
        w.force = false;
        w.last_draw = Some(now);
        let _lane = lane.enter();
        rf_trace::zone!("profiler.window");
        if let Err(e) = w.renderer.draw_frame(ui, None, &mut w.window, pw, ph, scale) {
            eprintln!("profiler window: render failed: {e}");
        }
        follow_ui(ui, &mut w.window, &mut w.last_cursor);
    }
}
