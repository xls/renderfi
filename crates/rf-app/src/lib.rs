//! rf-app: the small glue every renderfi app with a native window needs.
//!
//! - [`Renderer`]: the GPU renderer of the OS when available, else the CPU
//!   reference renderer (fatmap). [`GpuRenderer`] is the GPU backend this
//!   build has: Metal on macOS and iOS, Direct3D 12 on Windows, Vulkan
//!   elsewhere. [`RendererKind`] lists them and says which ones are tried
//!   on which window system; `RF_RENDERER=cpu` forces the CPU path.
//! - [`map_mods`], [`map_key`], [`map_button`]: rf-platform input to
//!   renderfi input.
//! - [`map_event`]: a whole window event as renderfi input, for apps that
//!   have nothing to do between the two (drags from other apps included).
//! - [`answer_drag`]: tell the window whether the UI takes a drag (after
//!   the UI saw the event), [`start_drag_out`]: turn a UI drag into a drag
//!   to other apps.
//! - [`Renderer::for_window`]: another window's renderer on the same GPU.
//! - [`AppWindow`]: a window with its own `Ui` and renderer, for apps with
//!   several windows (one `Ui` per window). [`WindowUi`]: what it shows (a
//!   `Ui`, or a `Ui` with widgets around it).
//! - [`encode_png`]: pixels to a PNG file in memory (to copy images).
//! - [`cursor_icon`]: the CSS `cursor` under the pointer as a platform cursor.
//! - [`auto_close`]: `RF_AUTOCLOSE_MS`, for checking an app without a person.
//! - [`use_assets`]: the app's asset files (a bundle, or `RF_ASSETS_DIR` with
//!   hot reload), with loads and file changes waking the event loop.
//! - [`clipboard_key`]: Ctrl+C, X and V in text fields.
//! - [`accessibility`], [`update_access`], [`clipboard_action`]: the screen
//!   reader bridge (rf-access) of the app; [`AppWindow::update_access`]
//!   gives it each window of an app with several.
//! - [`ToolHost`]: the developer tools of an app with a few lines in its
//!   loop: the profiler (rf-profiler) and the inspector (rf-inspector),
//!   each over the app, in a panel or in its own window, and the socket
//!   of the inspection protocol (rf-inspect) for outside tools.
//!   [`profiler_event`], [`Renderer::draw_profiled`] and [`ProfilerFiles`]
//!   are parts for apps that only want the profiler.
//! - [`services`], [`wake_services`], [`parent_window`]: desktop services
//!   (rf-services: file dialogs, notifications, single instance, opening
//!   URLs) whose answers wake the event loop.
//!
//! renderfi itself has no OS code; this crate is where the two meet.

use renderfi::{Action, Input, Key, Modifiers, PointerButton, ScrollPhase, ScrollSource, Surface, Ui};
pub use rf_access;
pub use rf_services;
use rf_platform as pf;

mod tools;
pub use rf_inspect;
pub use rf_inspector;
pub use rf_tool;
pub use tools::ToolHost;

/// The old name of [`ToolHost`], from when the profiler was the only tool.
pub type ProfilerHost = ToolHost;

/// The GPU backend of this system: Metal on macOS and iOS, Direct3D 12 on
/// Windows, Vulkan elsewhere.
/// Both have the same methods (`rf_render::gpu::Renderer`, `RenderTargets`).
#[cfg(target_vendor = "apple")]
pub use rf_metal::{LayerTarget as GpuTarget, MetalOptions as GpuOptions, MetalRenderer as GpuRenderer};
#[cfg(windows)]
pub use rf_d3d12::{D3d12Options as GpuOptions, D3d12Renderer as GpuRenderer, SwapchainTarget as GpuTarget};
#[cfg(not(any(target_vendor = "apple", windows)))]
pub use rf_vulkan::{SwapchainTarget as GpuTarget, VulkanOptions as GpuOptions, VulkanRenderer as GpuRenderer};

/// Name of the GPU API behind [`GpuRenderer`].
pub const GPU_API: &str = if cfg!(target_vendor = "apple") {
    "Metal"
} else if cfg!(windows) {
    "Direct3D 12"
} else {
    "Vulkan"
};
/// The kind of renderer that [`GpuRenderer`] is.
pub const GPU_KIND: RendererKind = if cfg!(target_vendor = "apple") {
    RendererKind::Metal
} else if cfg!(windows) {
    RendererKind::D3d12
} else {
    RendererKind::Vulkan
};

/// What an [`AppWindow`] shows: a [`Ui`] by itself, or a `Ui` with more
/// around it (widgets that see the input first, a host that keeps the `Ui`
/// elsewhere, as the C API does). Implement the methods that differ.
pub trait WindowUi {
    fn ui(&self) -> &Ui;
    fn ui_mut(&mut self) -> &mut Ui;
    /// One input event; returns the actions for the app. Default: `Ui::input`.
    fn input(&mut self, input: Input) -> Vec<Action> {
        self.ui_mut().input(input)
    }
    /// Called after each update of the UI, before the window decides to
    /// draw (rf-widgets places popups here). True: draw even if the UI
    /// did not change.
    fn after_update(&mut self) -> bool {
        false
    }
    /// How long the loop may sleep for what is around the UI (a tooltip
    /// that waits to show). `None`: until an event.
    fn timeout(&self) -> Option<std::time::Duration> {
        None
    }
}

impl WindowUi for Ui {
    fn ui(&self) -> &Ui {
        self
    }
    fn ui_mut(&mut self) -> &mut Ui {
        self
    }
}

/// One window of an app with its own [`Ui`] and [`Renderer`]. Apps with
/// several windows (a tool palette, popups) keep one per window: feed each
/// event to the window it names ([`AppWindow::event`]), then
/// [`AppWindow::draw`] every window. Windows share one GPU device.
///
/// `U` is usually the `Ui` itself; see [`WindowUi`] for the others.
pub struct AppWindow<U: WindowUi = Ui> {
    /// Declared before the window, so it is dropped (and its GPU surface
    /// freed) first.
    pub renderer: Renderer,
    pub window: pf::Window,
    pub ui: U,
    /// Draw at the next `draw` even if the UI did not change.
    pub force: bool,
    /// The title screen readers say (set it when you change the window's).
    pub title: String,
    /// The window has the keyboard focus (from `Event::Focused`).
    pub focused: bool,
    last_cursor: pf::CursorIcon,
}

impl<U: WindowUi> AppWindow<U> {
    /// Opens a window that shows `ui`. `share`: a renderer of another
    /// window, to use the same GPU device (`None` for the first window).
    pub fn open(platform: &mut pf::Platform, desc: &pf::WindowDesc, ui: U, share: Option<&Renderer>) -> Result<AppWindow<U>, pf::Error> {
        let window = platform.create_window(desc)?;
        let renderer = match share {
            Some(r) => r.for_window(&window),
            None => Renderer::new(&window),
        };
        Ok(AppWindow::with_renderer(platform, window, renderer, desc, ui))
    }

    /// [`AppWindow::open`] for a window the caller made, with the renderer
    /// it picked (the CPU one, when the app asks for it).
    pub fn with_renderer(platform: &pf::Platform, window: pf::Window, renderer: Renderer, desc: &pf::WindowDesc, mut ui: U) -> AppWindow<U> {
        ui.ui_mut().set_reduced_motion(platform.appearance().reduced_motion);
        AppWindow { renderer, window, ui, force: true, title: desc.title.clone(), focused: false, last_cursor: pf::CursorIcon::Default }
    }

    pub fn id(&self) -> pf::WindowId {
        self.window.id()
    }

    /// Gives one event to the UI and returns its actions: input, drags
    /// from other apps (accepted or refused for the node under the
    /// pointer), pasted text for a text field, and a frame after a resize.
    /// Events of other windows are ignored. Quit, close and app shortcuts
    /// are the app's: look at the event first.
    pub fn event(&mut self, event: &pf::Event) -> Vec<Action> {
        if event.window() != self.id() {
            return Vec::new();
        }
        match event {
            pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => {
                self.force = true;
                Vec::new()
            }
            pf::Event::Focused { focused, .. } => {
                self.focused = *focused;
                Vec::new()
            }
            pf::Event::Key { key, pressed, mods, .. } => {
                // a lone modifier has no UI key: tell the UI anyway (drags read it)
                self.ui.ui_mut().set_modifiers(key_mods(key, *pressed, *mods));
                map_event(event).map(|i| self.ui.input(i)).unwrap_or_default()
            }
            // typed text only goes to a text field or a native widget (a code editor)
            pf::Event::Text { .. } if self.ui.ui().editing().is_none() && !self.ui.ui().native_focused() => Vec::new(),
            pf::Event::Clipboard { text: Some(text), .. } => self.ui.ui_mut().insert_text(text),
            _ => {
                let actions = map_event(event).map(|i| self.ui.input(i)).unwrap_or_default();
                answer_drag(self.ui.ui(), &mut self.window, event);
                actions
            }
        }
    }

    /// Updates the UI and draws when the picture changed (or `force` is
    /// set). Then the cursor and the input method follow the UI. Returns
    /// true when it drew. An idle window costs nothing. A window that is
    /// not ready yet (a Wayland popup waiting for its parent's first frame,
    /// `Window::is_ready`) does not draw; its `Resized` comes later.
    pub fn draw(&mut self) -> bool {
        self.draw_with(None)
    }

    /// [`AppWindow::draw`] for the window the profiler watches: the
    /// profiler is brought up to date ([`ProfilerHost::frame`]: its own
    /// window opens, closes and draws), and the window draws with the
    /// viewer on top while it is over the app. Call it once per loop turn
    /// instead of `draw`, and give events to [`ProfilerHost::event`] first.
    pub fn draw_profiled(&mut self, platform: &mut pf::Platform, profiler: &mut ProfilerHost) -> bool {
        self.draw_with(Some((platform, profiler)))
    }

    fn draw_with(&mut self, mut profiler: Option<(&mut pf::Platform, &mut ProfilerHost)>) -> bool {
        if !self.window.is_ready() {
            return false;
        }
        let (pw, ph) = self.window.physical_size();
        let scale = self.window.scale();
        let ui = self.ui.ui_mut();
        // before asking the UI: a window moved to another screen draws again
        follow_screen(ui, &self.window);
        let mut changed = ui.needs_render(pw as f32 / scale, ph as f32 / scale);
        changed |= self.ui.after_update();
        if let Some((platform, p)) = profiler.as_mut() {
            changed |= p.frame(platform, &self.renderer, self.ui.ui_mut());
        }
        if !changed && !self.force {
            return false;
        }
        self.force = false;
        let ui = self.ui.ui_mut();
        let drawn = match profiler {
            Some((_, p)) => p.draw(&mut self.renderer, ui, &mut self.window, pw, ph, scale),
            None => self.renderer.draw(ui, &mut self.window, pw, ph, scale),
        };
        if let Err(e) = drawn {
            eprintln!("render failed: {e}");
        }
        follow_ui(ui, &mut self.window, &mut self.last_cursor);
        true
    }

    /// How long the loop may sleep for this window: a short time while an
    /// animation or a scroll motion runs, until the next frame of an
    /// animated image or a waiting scroll snap, else `None` (until an event).
    pub fn timeout(&self) -> Option<std::time::Duration> {
        let ui = self.ui.ui();
        if ui.is_animating() {
            return Some(ANIMATION_FRAME);
        }
        [ui.next_frame_in().map(std::time::Duration::from_secs_f64), self.ui.timeout()].into_iter().flatten().min()
    }

    /// This window's key in the app's screen reader bridge.
    pub fn access_key(&self) -> rf_access::WindowKey {
        self.id().0
    }

    /// What a screen reader asked of this window (press, set a value...),
    /// as actions: handle them like those of [`AppWindow::event`].
    pub fn access_actions(&mut self, access: &mut rf_access::Bridge) -> Vec<Action> {
        access.window(self.access_key()).actions(self.ui.ui_mut())
    }

    /// After [`AppWindow::draw`] (`drew`: what it returned): this window's
    /// title, focus, place and tree for the app's one screen reader
    /// bridge, where it is one frame. Costs nothing while no screen reader
    /// runs.
    pub fn update_access(&self, access: &mut rf_access::Bridge, drew: bool) {
        let active = access.is_active();
        let mut w = access.window(self.access_key());
        w.set_window(&self.title, self.focused);
        if active {
            w.set_geometry(self.window.screen_position(), self.window.scale());
            w.update(self.ui.ui(), drew);
        }
    }

    /// The window closes: its frame leaves the bridge.
    pub fn close_access(&self, access: &mut rf_access::Bridge) {
        access.window(self.access_key()).close();
    }
}

/// How often a window draws while something animates: the loop sleeps
/// this long at most ([`AppWindow::timeout`]).
pub const ANIMATION_FRAME: std::time::Duration = std::time::Duration::from_millis(8);

/// The modifiers held after a key event. A lone modifier has no UI key,
/// so its own press or release counts too (drags and Ctrl+wheel read it).
pub(crate) fn key_mods(key: &pf::Key, pressed: bool, mods: pf::Modifiers) -> Modifiers {
    let mut m = map_mods(mods);
    match key {
        pf::Key::Shift => m.shift = pressed,
        pf::Key::Control => m.ctrl = pressed,
        pf::Key::Alt => m.alt = pressed,
        _ => {}
    }
    m
}

/// After a window was drawn: its input method, cursor and warnings follow
/// the UI.
pub(crate) fn follow_ui(ui: &mut Ui, window: &mut pf::Window, last_cursor: &mut pf::CursorIcon) {
    window.set_ime_allowed(ui.editing().is_some() || ui.native_focused());
    if let Some(r) = ui.ime_area() {
        window.set_ime_cursor_area(r.x, r.y, r.width, r.height);
    }
    let cursor = cursor_icon(ui);
    if cursor != *last_cursor {
        window.set_cursor(cursor);
        *last_cursor = cursor;
    }
    for w in ui.take_warnings() {
        eprintln!("warning: {w}");
    }
}

/// The renderers there are. Which one an app gets is decided in one
/// place: [`RendererKind::order`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RendererKind {
    /// `rf-vulkan`: Linux (Wayland, X11).
    Vulkan,
    /// `rf-metal`: macOS and iOS.
    Metal,
    /// `rf-d3d12`: Windows.
    D3d12,
    /// fatmap on the CPU: works everywhere, also without a GPU.
    Cpu,
}

impl RendererKind {
    /// From a name: the values of `RF_RENDERER`.
    pub fn parse(name: &str) -> Option<RendererKind> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "vulkan" => RendererKind::Vulkan,
            "metal" => RendererKind::Metal,
            "d3d12" => RendererKind::D3d12,
            "cpu" => RendererKind::Cpu,
            _ => return None,
        })
    }

    /// The renderers to try for a window, best first. The CPU renderer
    /// is always last, so there is always one that works.
    ///
    /// | window system | order |
    /// |---|---|
    /// | Wayland, X11 | Vulkan, CPU |
    /// | Windows | D3D12, CPU |
    /// | macOS, iOS | Metal, CPU |
    /// | headless | CPU |
    ///
    /// `forced` (the value of `RF_RENDERER`) puts one kind first and
    /// leaves only the CPU renderer behind it. A build has one GPU
    /// renderer ([`GPU_KIND`]); another kind (Metal on Linux, Vulkan on
    /// Windows) is skipped when it is tried.
    pub fn order(handle: &pf::RawHandle, forced: Option<RendererKind>) -> &'static [RendererKind] {
        use RendererKind::*;
        match (forced, handle) {
            (_, pf::RawHandle::Headless) | (Some(Cpu), _) => &[Cpu],
            (Some(Vulkan), _) => &[Vulkan, Cpu],
            (Some(Metal), _) => &[Metal, Cpu],
            (Some(D3d12), _) => &[D3d12, Cpu],
            (None, pf::RawHandle::Wayland { .. } | pf::RawHandle::Xlib { .. }) => &[Vulkan, Cpu],
            (None, pf::RawHandle::Win32 { .. }) => &[D3d12, Cpu],
            (None, pf::RawHandle::AppKit { .. } | pf::RawHandle::UiKit { .. }) => &[Metal, Cpu],
        }
    }
}

/// A GPU renderer, or the CPU one as a fallback.
///
/// Vulkan, Metal and Direct3D 12 have the same methods and share the `Gpu`
/// variant ([`GpuRenderer`] is one of them, by OS). To have two GPU
/// backends in one build (Vulkan next to Direct3D 12 on Windows: rf-vulkan
/// has `create_win32_target` for it), add a variant here, its arm in
/// [`Renderer::try_new`] and in the `match`es below. The choice itself is
/// [`RendererKind::order`].
pub enum Renderer {
    /// [`GpuRenderer`]: Vulkan or Metal.
    Gpu { gpu: Box<GpuRenderer>, target: GpuTarget },
    Cpu(CpuTarget),
}

/// What the CPU renderer keeps for a window from frame to frame.
///
/// `surface` holds the app's last frame. The next frame draws only what
/// changed into it (`Ui::render_changes_into`), and the window gets only
/// those boxes (`Window::present_damaged`). A hover or a click then costs
/// a small part of a full frame.
#[derive(Default)]
pub struct CpuTarget {
    /// The app's frame, kept between frames.
    surface: Option<Surface>,
    /// The frame with the tools' overlays on top, while one is shown: the
    /// app's frame stays clean, so it still draws only its changes.
    composed: Option<Surface>,
    /// The boxes the last frame drew again (device pixels).
    damage: Vec<renderfi::PixelRect>,
    /// The same boxes as the window takes them.
    window_damage: Vec<pf::DamageRect>,
}

impl CpuTarget {
    /// The boxes of the window that the last frame drew again, in device
    /// pixels. One box for the whole window after a full frame.
    pub fn damage(&self) -> &[renderfi::PixelRect] {
        &self.damage
    }
}

impl Renderer {
    /// The CPU renderer (fatmap). It works for every window.
    pub fn cpu() -> Renderer {
        Renderer::Cpu(CpuTarget::default())
    }

    /// The boxes of the window that the last frame drew again, in device
    /// pixels: the damage of the CPU renderer. `None` for a GPU renderer,
    /// which draws every frame in full for now.
    pub fn damage(&self) -> Option<&[renderfi::PixelRect]> {
        match self {
            Renderer::Cpu(cpu) => Some(cpu.damage()),
            Renderer::Gpu { .. } => None,
        }
    }

    /// The best renderer for the window (see [`RendererKind::order`];
    /// `RF_RENDERER` picks one). When a GPU renderer cannot start, a note
    /// goes to stderr and the next one is tried.
    pub fn new(window: &pf::Window) -> Renderer {
        let forced = std::env::var("RF_RENDERER").ok().and_then(|v| RendererKind::parse(&v));
        RendererKind::order(&window.raw_handle(), forced)
            .iter()
            .find_map(|kind| Renderer::try_new(*kind, window))
            .unwrap_or(Renderer::cpu())
    }

    /// One kind of renderer for the window. `None`: it cannot run here.
    fn try_new(kind: RendererKind, window: &pf::Window) -> Option<Renderer> {
        match kind {
            RendererKind::Cpu => Some(Renderer::cpu()),
            // Vulkan, Metal or Direct3D 12: the one this build has.
            kind if kind == GPU_KIND => match GpuRenderer::new(&GpuOptions::default()) {
                // `on_window` gives the CPU renderer when it has no surface:
                // that is "cannot run here" for this kind.
                Ok(gpu) => Some(Renderer::on_window(Box::new(gpu), window)).filter(|r| !matches!(r, Renderer::Cpu(..))),
                Err(e) => {
                    eprintln!("{GPU_API} not available ({e}); trying the next renderer");
                    None
                }
            },
            // a GPU API that this build does not have
            RendererKind::Vulkan | RendererKind::Metal | RendererKind::D3d12 => None,
        }
    }

    /// A renderer for another window. On the GPU it shares this one's
    /// device (one GPU device for all windows, a swapchain or layer per window);
    /// otherwise it is a CPU renderer too. Declare it after its window.
    pub fn for_window(&self, window: &pf::Window) -> Renderer {
        match self {
            Renderer::Gpu { gpu, .. } => match gpu.share_device(&GpuOptions::default()) {
                Ok(g) => Renderer::on_window(Box::new(g), window),
                Err(e) => {
                    eprintln!("no second {GPU_API} renderer ({e}); using the CPU renderer");
                    Renderer::cpu()
                }
            },
            Renderer::Cpu(..) => Renderer::cpu(),
        }
    }

    /// A renderer for a tool's own window (the profiler's): on the same GPU
    /// as this one ([`Renderer::for_window`]), its GPU time on the lane "GPU
    /// tools" (never the app's), and a present that does not wait for the
    /// display, so the tool's window cannot hold up the app's loop (a
    /// hidden window on Wayland would otherwise block it).
    pub fn for_tool_window(&self, window: &pf::Window) -> Renderer {
        let mut r = self.for_window(window);
        if let Renderer::Gpu { gpu, target } = &mut r {
            gpu.set_tool_timing(true);
            target.set_vsync(false);
        }
        r
    }

    /// `gpu` drawing into `window`, or the CPU renderer when the window
    /// has nothing the GPU can draw to.
    fn on_window(mut gpu: Box<GpuRenderer>, window: &pf::Window) -> Renderer {
        let target = match window.raw_handle() {
            #[cfg(not(any(target_vendor = "apple", windows)))]
            pf::RawHandle::Wayland { display, surface } => gpu.create_wayland_target(display, surface),
            #[cfg(not(any(target_vendor = "apple", windows)))]
            pf::RawHandle::Xlib { display, window } => gpu.create_xlib_target(display, window as _),
            #[cfg(windows)]
            pf::RawHandle::Win32 { hwnd, .. } => gpu.create_hwnd_target(hwnd),
            // SAFETY: the platform gives its live view, and windows are made
            // and drawn on the main thread.
            #[cfg(target_os = "macos")]
            pf::RawHandle::AppKit { ns_view, .. } => unsafe { gpu.create_view_target(ns_view) },
            #[cfg(target_os = "ios")]
            pf::RawHandle::UiKit { ui_view } => unsafe { gpu.create_view_target(ui_view) },
            _ => return Renderer::cpu(),
        };
        match target {
            Ok(target) => Renderer::Gpu { gpu, target },
            Err(e) => {
                eprintln!("no {GPU_API} surface ({e}); using the CPU renderer");
                Renderer::cpu()
            }
        }
    }

    /// The GPU renderer, when one runs (for render targets: 3D views,
    /// custom renderers).
    pub fn gpu(&mut self) -> Option<&mut GpuRenderer> {
        match self {
            Renderer::Gpu { gpu, .. } => Some(gpu),
            Renderer::Cpu(..) => None,
        }
    }

    pub fn name(&self) -> String {
        match self {
            Renderer::Gpu { gpu, .. } => format!("{GPU_API} on {}", gpu.device_name()),
            Renderer::Cpu(..) => "CPU (fatmap)".into(),
        }
    }

    /// Render `ui` at `pw x ph` physical pixels and show it in `window`.
    /// For the profiler (rf-trace) this is the end of a frame.
    pub fn draw(&mut self, ui: &mut Ui, window: &mut pf::Window, pw: u32, ph: u32, scale: f32) -> Result<(), String> {
        let drawn = {
            rf_trace::zone!("app.draw");
            self.draw_frame(ui, Vec::new(), window, pw, ph, scale)
        };
        rf_trace::frame_mark();
        drawn
    }

    /// [`Renderer::draw`] with the profiler's viewer on top while it is
    /// open over the app. The viewer is a UI of its own: its layout and
    /// drawing are recorded as the profiler's work, not the app's.
    pub fn draw_profiled(&mut self, ui: &mut Ui, profiler: &mut rf_profiler::Profiler, window: &mut pf::Window, pw: u32, ph: u32, scale: f32) -> Result<(), String> {
        let drawn = {
            rf_trace::zone!("app.draw");
            self.draw_frame(ui, profiler.overlay().into_iter().collect(), window, pw, ph, scale)
        };
        rf_trace::frame_mark();
        drawn
    }

    /// Render `ui` and show it, with the tools' own UIs in `overlays` on
    /// top, in order. Each tool's layout and drawing are recorded on its
    /// own lane, not as the app's work. No zone of its own and no frame
    /// mark: the caller says whose work the frame is.
    pub fn draw_frame(&mut self, ui: &mut Ui, mut overlays: Vec<rf_tool::OverlayFrame>, window: &mut pf::Window, pw: u32, ph: u32, scale: f32) -> Result<(), String> {
        if pw == 0 || ph == 0 {
            return Ok(()); // a minimized window (`Window::physical_size`): nothing to draw
        }
        follow_screen(ui, window);
        follow_material(ui, window);
        // a transparent window starts from nothing, not from black
        let transparent = window.is_transparent();
        let clear = clear_color(transparent);
        ui.set_clear_color(clear);
        let (w, h) = (pw as f32 / scale, ph as f32 / scale);
        let drawn = match self {
            Renderer::Gpu { gpu, target } => {
                target.set_transparent(transparent);
                ui.set_pixel_scale(scale);
                let (list, fonts) = ui.prepare_frame(w, h);
                if overlays.is_empty() {
                    gpu.present(target, list, fonts, pw, ph, scale, clear).map_err(|e| e.to_string())
                } else {
                    // a tool's layout and its share of the drawing are the tool's work
                    let prepare = |o: &mut rf_tool::OverlayFrame| {
                        let _lane = o.lane.enter();
                        rf_trace::zone!("tool.prepare");
                        o.ui.set_pixel_scale(scale);
                        o.ui.prepare_frame(w, h).0.clone()
                    };
                    let mut rest = overlays.split_off(1);
                    let rf_tool::OverlayFrame { ui: viewer, mut lane } = overlays.pop().expect("one overlay");
                    // more tools over the app: their lists go after the first one's
                    let more: Vec<renderfi::DisplayList> = rest.iter_mut().map(prepare).collect();
                    let first = {
                        let _lane = lane.enter();
                        rf_trace::zone!("tool.prepare");
                        viewer.set_pixel_scale(scale);
                        viewer.prepare_frame(w, h).0
                    };
                    let all;
                    let over = if more.is_empty() {
                        first
                    } else {
                        let mut list = first.clone();
                        more.into_iter().for_each(|l| list.list(std::sync::Arc::new(l), (0.0, 0.0)));
                        all = list;
                        &all
                    };
                    present_with_overlay(gpu, target, list, over, &mut lane, fonts, pw, ph, scale, clear)
                }
                .map(|()| {
                    // the swapchain committed a frame: popups waiting for it open
                    window.frame_presented();
                })
            }
            Renderer::Cpu(cpu) => {
                if cpu.surface.as_ref().is_none_or(|s| s.width() != pw || s.height() != ph) {
                    // a new size: nothing is kept
                    cpu.surface = Some(Surface::new(pw.max(1), ph.max(1)));
                    cpu.composed = None;
                }
                let s = cpu.surface.as_mut().unwrap();
                ui.render_changes_into(s, scale, &mut cpu.damage);
                if overlays.is_empty() {
                    if cpu.composed.take().is_some() {
                        // the overlay went away: the window still shows it
                        cpu.damage.clear();
                        cpu.damage.push(renderfi::PixelRect::new(0, 0, pw as i32, ph as i32));
                    }
                    cpu.window_damage.clear();
                    cpu.window_damage.extend(cpu.damage.iter().map(|r| pf::DamageRect { x: r.x0 as u32, y: r.y0 as u32, width: r.width() as u32, height: r.height() as u32 }));
                    let (pixels, stride) = s.pixels();
                    rf_trace::zone!("cpu.present");
                    let shown = window.present_damaged(pixels, pw, ph, stride, &cpu.window_damage).map_err(|e| e.to_string());
                    // the root's wish for a material is known after the layout
                    follow_material(ui, window);
                    return shown;
                }
                // Tools draw over a copy: the app's frame stays as it is, and
                // the app's render time is the same with and without a tool.
                let composed = cpu.composed.get_or_insert_with(|| Surface::new(pw.max(1), ph.max(1)));
                composed.copy_rect(s, renderfi::PixelRect::new(0, 0, pw as i32, ph as i32));
                for rf_tool::OverlayFrame { ui: viewer, mut lane } in overlays {
                    let _lane = lane.enter();
                    rf_trace::zone!("tool.draw");
                    viewer.render_over(composed, scale);
                }
                let (pixels, stride) = composed.pixels();
                rf_trace::zone!("cpu.present");
                window.present(pixels, pw, ph, stride).map_err(|e| e.to_string())
            }
        };
        // the root's wish for a material is known after the layout
        follow_material(ui, window);
        drawn
    }
}

/// The color a window's frame starts from (straight alpha 0xAARRGGBB):
/// nothing for a transparent window, black for every other one.
pub fn clear_color(transparent: bool) -> u32 {
    if transparent { 0 } else { 0xFF00_0000 }
}

/// The window's material follows the UI, and the UI knows what the window
/// shows: the root's CSS `window-material` goes to the window when it
/// changes, and the material the OS gave goes back to the styles (`@media
/// (window-material: ...)`). A root that asks for nothing leaves the
/// window's own material (`WindowDesc::material`) alone. Where the OS has
/// no material the styles see `none`: the root keeps its plain background,
/// and `backdrop-filter` blurs the app's own content.
pub fn follow_material(ui: &mut Ui, window: &mut pf::Window) {
    if let Some(wanted) = ui.take_window_material_wish() {
        window.set_material(wanted);
    }
    let shown = window.material();
    if shown != ui.window_material() {
        ui.set_window_material(shown);
        window.request_redraw();
    }
}

/// Tell `ui` about the screen `window` is on: the layout of its color
/// stripes, for LCD text. Each window has its own UI, and each can be on
/// another screen (or move to one), so this is done per window before every
/// frame. A changed layout makes the UI want a new frame.
pub fn follow_screen(ui: &mut Ui, window: &pf::Window) {
    ui.set_subpixel_order(subpixel_order(window.subpixel()));
}

/// Present the frame's list with the profiler's viewer on top. Vulkan
/// draws the viewer's list after the app's and times it on the lane "GPU
/// tools", so it does not count as the app's GPU time.
#[cfg(not(any(target_vendor = "apple", windows)))]
#[allow(clippy::too_many_arguments)]
fn present_with_overlay(gpu: &mut GpuRenderer, target: &mut GpuTarget, list: &renderfi::DisplayList, over: &renderfi::DisplayList, lane: &mut rf_trace::Lane, fonts: &renderfi::FontCollection, pw: u32, ph: u32, scale: f32, clear: u32) -> Result<(), String> {
    let overlay = rf_vulkan::Overlay { list: over, lane };
    gpu.present_with_overlay(target, list, Some(overlay), fonts, pw, ph, scale, clear).map_err(|e| e.to_string())
}

/// Present the frame's list with the profiler's viewer on top. Metal and
/// Direct3D 12 draw one list: the app's is copied with the viewer's after
/// it (on the profiler's lane), and the viewer's GPU time is not split
/// from the app's yet.
#[cfg(any(target_vendor = "apple", windows))]
#[allow(clippy::too_many_arguments)]
fn present_with_overlay(gpu: &mut GpuRenderer, target: &mut GpuTarget, list: &renderfi::DisplayList, over: &renderfi::DisplayList, lane: &mut rf_trace::Lane, fonts: &renderfi::FontCollection, pw: u32, ph: u32, scale: f32, clear: u32) -> Result<(), String> {
    let both = {
        let _lane = lane.enter();
        let mut both = list.clone();
        both.list(std::sync::Arc::new(over.clone()), (0.0, 0.0));
        both
    };
    gpu.present(target, &both, fonts, pw, ph, scale, clear).map_err(|e| e.to_string())
}

/// The platform's stripe layout as the UI wants it (`None`: gray text).
pub fn subpixel_order(s: pf::Subpixel) -> Option<renderfi::SubpixelOrder> {
    use renderfi::SubpixelOrder as Order;
    match s {
        pf::Subpixel::Unknown | pf::Subpixel::None => None,
        pf::Subpixel::Rgb => Some(Order::Rgb),
        pf::Subpixel::Bgr => Some(Order::Bgr),
        pf::Subpixel::VerticalRgb => Some(Order::VRgb),
        pf::Subpixel::VerticalBgr => Some(Order::VBgr),
    }
}

/// The UI's shortcuts are written with Ctrl (Ctrl+C, Ctrl+A, Ctrl+Z). On
/// macOS the Command key does that job, so there Command also counts as
/// Ctrl for the UI (see `pf::Modifiers::command`).
pub fn map_mods(m: pf::Modifiers) -> Modifiers {
    Modifiers { shift: m.shift, ctrl: m.ctrl || (cfg!(target_os = "macos") && m.logo), alt: m.alt, logo: m.logo }
}

pub fn map_button(b: pf::MouseButton) -> PointerButton {
    match b {
        pf::MouseButton::Left => PointerButton::Primary,
        pf::MouseButton::Right => PointerButton::Secondary,
        pf::MouseButton::Middle => PointerButton::Middle,
        pf::MouseButton::Other(n) => PointerButton::Other(n),
    }
}

/// What made a wheel event, for the scroll physics.
pub fn map_wheel_source(s: pf::WheelSource) -> ScrollSource {
    match s {
        pf::WheelSource::Unknown => ScrollSource::Unknown,
        pf::WheelSource::Wheel => ScrollSource::Wheel,
        pf::WheelSource::Touchpad => ScrollSource::Touchpad,
    }
}

/// A touchpad scroll's phase (`Event::ScrollPhase`). None for `Changed`.
pub fn map_scroll_phase(phase: pf::GesturePhase, momentum: bool) -> Option<ScrollPhase> {
    Some(match (phase, momentum) {
        (pf::GesturePhase::Began, false) => ScrollPhase::Began,
        (pf::GesturePhase::Ended, false) => ScrollPhase::Ended,
        (pf::GesturePhase::Cancelled, false) => ScrollPhase::Cancelled,
        (pf::GesturePhase::Began, true) => ScrollPhase::MomentumBegan,
        (pf::GesturePhase::Ended | pf::GesturePhase::Cancelled, true) => ScrollPhase::MomentumEnded,
        (pf::GesturePhase::Changed, _) => return None,
    })
}

pub fn map_key(k: &pf::Key) -> Option<Key> {
    Some(match k {
        pf::Key::Char(c) => Key::Char(*c),
        pf::Key::Space => Key::Char(' '),
        pf::Key::Enter => Key::Enter,
        pf::Key::Tab => Key::Tab,
        pf::Key::Backspace => Key::Backspace,
        pf::Key::F(n) => Key::F(*n),
        pf::Key::Delete => Key::Delete,
        pf::Key::Escape => Key::Escape,
        pf::Key::Left => Key::Left,
        pf::Key::Right => Key::Right,
        pf::Key::Up => Key::Up,
        pf::Key::Down => Key::Down,
        pf::Key::Home => Key::Home,
        pf::Key::End => Key::End,
        pf::Key::PageUp => Key::PageUp,
        pf::Key::PageDown => Key::PageDown,
        _ => return None,
    })
}

/// The renderfi input for a window event. None: not an input event, or a
/// key renderfi has no name for. Apps with shortcuts look at key events
/// before they pass them on.
pub fn map_event(event: &pf::Event) -> Option<Input> {
    Some(match event {
        pf::Event::PointerMoved { x, y, .. } => Input::PointerMove { x: *x, y: *y },
        pf::Event::PointerLeft { .. } => Input::PointerLeave,
        pf::Event::PointerButton { x, y, button, pressed: true, mods, .. } => Input::PointerDown { x: *x, y: *y, button: map_button(*button), mods: map_mods(*mods) },
        pf::Event::PointerButton { x, y, button, pressed: false, .. } => Input::PointerUp { x: *x, y: *y, button: map_button(*button) },
        pf::Event::Wheel { dx, dy, source, .. } => Input::Scroll { dx: *dx, dy: *dy, source: map_wheel_source(*source) },
        pf::Event::ScrollPhase { phase, momentum, .. } => Input::ScrollPhase(map_scroll_phase(*phase, *momentum)?),
        pf::Event::Key { key, pressed, mods, .. } => Input::Key { key: map_key(key)?, pressed: *pressed, mods: map_mods(*mods) },
        pf::Event::Text { text, .. } => Input::Text(text.clone()),
        pf::Event::ImePreedit { text, .. } => Input::ImePreedit(text.clone()),
        pf::Event::DragEnter { x, y, mimes, .. } => Input::DropEnter { x: *x, y: *y, mimes: mimes.clone() },
        pf::Event::DragMove { x, y, .. } => Input::DropMove { x: *x, y: *y },
        pf::Event::DragLeave { .. } | pf::Event::Drop { data: None, .. } => Input::DropLeave,
        pf::Event::Drop { x, y, data: Some(item), .. } => Input::Drop { x: *x, y: *y, mime: item.mime.clone(), data: item.bytes.clone() },
        _ => return None,
    })
}

/// After the UI saw a `DragEnter` or `DragMove`: accept the drag in the
/// format the node under the pointer takes (`on-drop` with `drop-accept`),
/// or refuse it. Does nothing for other events, so call it for every event.
pub fn answer_drag(ui: &Ui, window: &mut pf::Window, event: &pf::Event) {
    if matches!(event, pf::Event::DragEnter { .. } | pf::Event::DragMove { .. }) {
        window.accept_drop(ui.drop_accept().as_deref(), pf::DragAction::Copy);
    }
}

/// True when (x, y) is outside the window: a UI drag that gets there can
/// become a drag to other apps ([`start_drag_out`]).
pub fn outside(window: &pf::Window, x: f32, y: f32) -> bool {
    let (w, h, _) = window.size();
    x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32
}

/// Turns the running UI drag into a drag of `data` to other apps (or other
/// windows): starts it on the window and tells the UI that the system has
/// the pointer now. Returns the UI's `drag-cancel` action. The end comes as
/// `Event::DragEnded`.
pub fn start_drag_out(ui: &mut Ui, window: &mut pf::Window, data: pf::MimeData, actions: &[pf::DragAction], icon: Option<&pf::DragIcon>) -> Vec<Action> {
    window.start_drag(data, actions, icon);
    ui.input(Input::PointerCancel)
}

/// A PNG file of premultiplied 0xAARRGGBB pixels (`width * height`, rows
/// top to bottom), for `MimeData::with_png` (`Surface::png_bytes` makes
/// it). Decode PNGs with `renderfi::rf_image::decode`.
pub fn encode_png(pixels: &[u32], width: u32, height: u32) -> std::io::Result<Vec<u8>> {
    if width == 0 || height == 0 || pixels.len() < width as usize * height as usize {
        return Err(std::io::Error::other("encode_png: the pixels do not fill the size"));
    }
    let mut s = Surface::new(width, height);
    let (dst, stride) = s.pixels_mut();
    for (row, src) in pixels.chunks_exact(width as usize).take(height as usize).enumerate() {
        dst[row * stride as usize..][..width as usize].copy_from_slice(src);
    }
    s.png_bytes()
}

/// Give a window event to the profiler before the app uses it: one line at
/// the top of the event loop,
/// `if rf_app::profiler_event(&mut profiler, &mut ui, &event) { continue; }`.
/// True when the profiler used the event: its shortcut (Ctrl+Shift+P),
/// pointer input over the viewer, keys after a click into the viewer, or
/// all input while it is modal. Draw with [`Renderer::draw_profiled`], and
/// add [`rf_profiler::Profiler::timeout`] to the loop's timeout so that the
/// live view refreshes while the app is idle.
pub fn profiler_event(profiler: &mut rf_profiler::Profiler, ui: &mut Ui, event: &pf::Event) -> bool {
    tools::tool_event(profiler, ui, event)
}

/// The `cursor` CSS value under the pointer as a platform cursor.
pub fn cursor_icon(ui: &Ui) -> pf::CursorIcon {
    let name = ui.context().atom_name(ui.cursor()).unwrap_or_default();
    match &*name {
        "pointer" => pf::CursorIcon::Pointer,
        "text" => pf::CursorIcon::Text,
        "move" => pf::CursorIcon::Move,
        "ew-resize" => pf::CursorIcon::ResizeHorizontal,
        "ns-resize" => pf::CursorIcon::ResizeVertical,
        "grab" => pf::CursorIcon::Grab,
        "grabbing" => pf::CursorIcon::Grabbing,
        "not-allowed" => pf::CursorIcon::NotAllowed,
        "crosshair" => pf::CursorIcon::Crosshair,
        _ => pf::CursorIcon::Default,
    }
}

/// Read asset files from `shipped` (usually the bundle made by
/// `rf_bundle::embed` in build.rs), or from the `RF_ASSETS_DIR` folder when
/// it is set (development: edited files reload live). Finished loads, image
/// decodes and changed files wake `platform.wait_events`.
pub fn use_assets(ui: &mut Ui, platform: &pf::Platform, shipped: impl renderfi::AssetSource) {
    ui.set_assets_or_env(shipped);
    wake_on_assets(ui, platform);
}

/// Wake `platform.wait_events` when asset files arrive or change, and when
/// async image decodes end.
pub fn wake_on_assets(ui: &mut Ui, platform: &pf::Platform) {
    let waker = platform.waker();
    ui.set_wake_callback(move || waker.wake());
}

/// `RF_AUTOCLOSE_MS`: close the app after this long (for checking a
/// window without a person). `None` when unset.
pub fn auto_close() -> Option<std::time::Duration> {
    std::env::var("RF_AUTOCLOSE_MS").ok().and_then(|v| v.parse::<u64>().ok()).map(std::time::Duration::from_millis)
}

/// The screen reader bridge of an app (see `rf_access`): one for all its
/// windows. It wakes the event loop when a screen reader asks for
/// something. It stays off, and costs nothing, while no screen reader
/// runs, and always on the headless backend (so tests never touch the
/// session bus).
///
/// In the event loop of an app with one window: give `Event::Focused` to
/// `Bridge::set_window`, handle the actions of `Bridge::actions` like those
/// of `Ui::input`, and call [`update_access`] after each turn. With several
/// windows: [`AppWindow::access_actions`] and [`AppWindow::update_access`].
pub fn accessibility(platform: &pf::Platform, app_name: &str) -> rf_access::Bridge {
    if platform.backend() == pf::Backend::Headless {
        return rf_access::Bridge::off();
    }
    let waker = platform.waker();
    rf_access::Bridge::start(rf_access::Options::new(app_name), move || waker.wake())
}

/// `Bridge::update` for an app with one window, plus the window's place
/// on the screen (X11), so screen readers get screen coordinates. Call it
/// after each turn of the loop; it costs nothing while no screen reader
/// runs.
pub fn update_access(access: &mut rf_access::Bridge, window: &pf::Window, ui: &Ui, drew: bool) {
    if access.is_active() {
        access.set_geometry(window.screen_position(), window.scale());
        access.update(ui, drew);
    }
}

/// Carries out a screen reader's copy, cut or paste (an action named
/// `rf_access::CLIPBOARD`) as the keys do: copy and cut put the selected
/// text on the clipboard, paste asks for the clipboard (the text comes as
/// `Event::Clipboard`). Returns false for other actions.
pub fn clipboard_action(window: &mut pf::Window, ui: &mut Ui, action: &Action) -> bool {
    if &*action.name != rf_access::CLIPBOARD {
        return false;
    }
    clipboard_op(window, ui, action.event);
    true
}

/// The clipboard keys of a text field: Ctrl+C, Ctrl+X and Ctrl+V (Command
/// on macOS) while a field is edited do what [`clipboard_action`] does.
/// True when the event was such a key: then do not use it as a shortcut,
/// but still give it to the UI (it does nothing with it). Apps that handle
/// these keys themselves do not call it.
pub fn clipboard_key(window: &mut pf::Window, ui: &mut Ui, event: &pf::Event) -> bool {
    let pf::Event::Key { key: pf::Key::Char(c), pressed: true, mods, .. } = event else { return false };
    if !mods.command() || ui.editing().is_none() {
        return false;
    }
    match c {
        'c' => clipboard_op(window, ui, "copy"),
        'x' => clipboard_op(window, ui, "cut"),
        'v' => clipboard_op(window, ui, "paste"),
        _ => return false,
    }
    true
}

/// Copy, cut or paste ("copy", "cut", "paste") for the edited text.
fn clipboard_op(window: &mut pf::Window, ui: &mut Ui, op: &str) {
    match op {
        "paste" => window.request_clipboard(),
        cut_or_copy => {
            if let Some(text) = ui.selected_text() {
                window.set_clipboard(&text);
                if cut_or_copy == "cut" {
                    ui.insert_text("");
                }
            }
        }
    }
}

/// Desktop services (see `rf_services`) whose answers wake
/// `platform.wait_events`. Nothing runs until a service is used. In the
/// event loop, handle `services.take_events()` after the window events.
pub fn services(platform: &pf::Platform, options: rf_services::Options) -> rf_services::Services {
    let mut s = rf_services::Services::new(options);
    wake_services(&mut s, platform);
    s
}

/// Makes `services` wake `platform.wait_events`, for services made before
/// the platform (single instance is checked first thing in `main`).
pub fn wake_services(services: &mut rf_services::Services, platform: &pf::Platform) {
    let waker = platform.waker();
    services.set_waker(move || waker.wake());
    // What the OS asks of the running app (macOS: files and links to open,
    // a click on the Dock icon) comes through the platform layer.
    let handle = services.handle();
    platform.set_app_handler(move |event| {
        handle.send(match event {
            pf::AppEvent::OpenUrls(urls) => {
                rf_services::Event::Launch(rf_services::Launch { args: Vec::new(), cwd: std::env::current_dir().unwrap_or_default(), urls })
            }
            pf::AppEvent::Reopen => rf_services::Event::Reopen,
        })
    });
}

/// The window as a dialog parent. On Linux the portal gets
/// `Window::export_handle`: `x11:<id>`, or on Wayland `wayland:<handle>`
/// exported with xdg-foreign (without it the dialog has no parent).
pub fn parent_window(window: &pf::Window) -> rf_services::ParentWindow {
    match window.raw_handle() {
        // Windows: the dialog is owned by the window
        pf::RawHandle::Win32 { hwnd, .. } => rf_services::ParentWindow::Win32(hwnd as isize),
        // macOS: the dialog opens as a sheet on the window
        pf::RawHandle::AppKit { ns_window, .. } => rf_services::ParentWindow::AppKit(ns_window as usize),
        _ => window.export_handle().map_or(rf_services::ParentWindow::None, rf_services::ParentWindow::Portal),
    }
}

/// The profiler's Save, Load and Export JSON through the desktop's file
/// dialogs (rf-services) instead of the path field. Once per loop turn call
/// [`ProfilerFiles::ask`]; give each event of `Services::take_events` to
/// [`ProfilerFiles::answer`] first.
pub struct ProfilerFiles {
    parent: rf_services::ParentWindow,
    /// The open dialog and what its file is for.
    asked: Option<(rf_services::RequestId, rf_profiler::FileAction)>,
}

impl ProfilerFiles {
    /// Turns the profiler's path field off: it asks for files from now on.
    pub fn new(profiler: &mut rf_profiler::Profiler, parent: rf_services::ParentWindow) -> ProfilerFiles {
        profiler.set_ask_for_files(true);
        ProfilerFiles { parent, asked: None }
    }

    /// Open a file dialog when the viewer asked for a file.
    pub fn ask(&mut self, profiler: &mut rf_profiler::Profiler, services: &mut rf_services::Services) {
        use rf_profiler::FileAction;
        let Some(request) = profiler.take_file_request() else { return };
        let (title, filter, patterns) = match request.action {
            FileAction::Save => ("Save the capture", "Captures", ["*.rftrace"]),
            FileAction::Load => ("Load a capture", "Captures", ["*.rftrace"]),
            FileAction::Export => ("Export Chrome trace JSON", "Chrome trace JSON", ["*.json"]),
        };
        let dialog = rf_services::FileDialog::new(title).filter(filter, &patterns).filter("All files", &["*"]).parent(self.parent.clone());
        let id = match request.action {
            FileAction::Load => services.open_files(&dialog),
            _ => services.save_file(&dialog.name(&request.suggested)),
        };
        self.asked = Some((id, request.action));
    }

    /// Give a services event to the profiler if it is the answer to its
    /// dialog. True when it was.
    pub fn answer(&mut self, profiler: &mut rf_profiler::Profiler, ui: &mut Ui, event: &rf_services::Event) -> bool {
        let Some((id, action)) = self.asked else { return false };
        match event {
            rf_services::Event::Files { request, paths } if *request == id => profiler.file_chosen(ui, action, paths.first().map(|p| p.as_path())),
            rf_services::Event::Failed { request, .. } if *request == id => profiler.file_chosen(ui, action, None),
            _ => return false,
        }
        self.asked = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer_order() {
        use RendererKind::*;
        let null = std::ptr::null_mut();
        let wayland = pf::RawHandle::Wayland { display: null, surface: null };
        let x11 = pf::RawHandle::Xlib { display: null, window: 0 };
        let win32 = pf::RawHandle::Win32 { hwnd: null, hinstance: null };
        // Vulkan stays the default on Linux
        assert_eq!(RendererKind::order(&wayland, None), [Vulkan, Cpu]);
        assert_eq!(RendererKind::order(&x11, None), [Vulkan, Cpu]);
        assert_eq!(RendererKind::order(&win32, None), [D3d12, Cpu]);
        assert_eq!(RendererKind::order(&pf::RawHandle::Headless, None), [Cpu]);
        assert_eq!(RendererKind::order(&pf::RawHandle::AppKit { ns_view: null, ns_window: null }, None), [Metal, Cpu]);
        assert_eq!(RendererKind::order(&pf::RawHandle::UiKit { ui_view: null }, None), [Metal, Cpu]);
        // the GPU renderer of this build is one of them
        assert_eq!(GPU_KIND, if cfg!(target_vendor = "apple") { Metal } else if cfg!(windows) { D3d12 } else { Vulkan });
        // RF_RENDERER
        assert_eq!(RendererKind::order(&win32, Some(Vulkan)), [Vulkan, Cpu]);
        assert_eq!(RendererKind::order(&wayland, Some(Cpu)), [Cpu]);
        assert_eq!(RendererKind::order(&wayland, Some(D3d12)), [D3d12, Cpu]);
        assert_eq!(RendererKind::order(&pf::RawHandle::Headless, Some(Vulkan)), [Cpu]);
        assert_eq!(RendererKind::parse("CPU"), Some(Cpu));
        assert_eq!(RendererKind::parse("d3d12"), Some(D3d12));
        assert_eq!(RendererKind::parse("metal"), Some(Metal));
        assert_eq!(RendererKind::parse("opengl"), None);
    }

    #[test]
    fn headless_windows_are_no_dialog_parents() {
        let mut platform = pf::Platform::headless();
        let window = platform.create_window(&pf::WindowDesc::default()).unwrap();
        assert_eq!(parent_window(&window), rf_services::ParentWindow::None);
    }

    #[test]
    fn png_round_trip() {
        let pixels = [0xffff_0000, 0xff00_ff00, 0x8000_0080, 0x0000_0000, 0xff00_00ff, 0xffff_ffff];
        let png = encode_png(&pixels, 3, 2).unwrap();
        assert_eq!(&png[1..4], b"PNG");
        let img = renderfi::rf_image::decode(&png).unwrap();
        assert_eq!((img.width(), img.height()), (3, 2));
        assert_eq!(img.pixels(), pixels);
        assert!(encode_png(&pixels, 4, 2).is_err());
    }

    #[test]
    fn drag_events_become_drop_input() {
        let w = pf::WindowId(1);
        let enter = pf::Event::DragEnter { window: w, x: 1.0, y: 2.0, mimes: vec!["text/uri-list".into()] };
        assert_eq!(map_event(&enter), Some(Input::DropEnter { x: 1.0, y: 2.0, mimes: vec!["text/uri-list".into()] }));
        assert_eq!(map_event(&pf::Event::DragMove { window: w, x: 3.0, y: 4.0 }), Some(Input::DropMove { x: 3.0, y: 4.0 }));
        assert_eq!(map_event(&pf::Event::DragLeave { window: w }), Some(Input::DropLeave));
        let item = pf::DataItem::new("text/plain;charset=utf-8", "hi");
        let drop = pf::Event::Drop { window: w, x: 5.0, y: 6.0, action: pf::DragAction::Copy, data: Some(item) };
        assert_eq!(map_event(&drop), Some(Input::Drop { x: 5.0, y: 6.0, mime: "text/plain;charset=utf-8".into(), data: b"hi".to_vec() }));
        let failed = pf::Event::Drop { window: w, x: 5.0, y: 6.0, action: pf::DragAction::Copy, data: None };
        assert_eq!(map_event(&failed), Some(Input::DropLeave));
    }

    #[test]
    fn the_ui_answers_drags_over_the_window() {
        let mut platform = pf::Platform::headless();
        let mut window = platform.create_window(&pf::WindowDesc { width: 200, height: 100, ..Default::default() }).unwrap();
        let mut ui = Ui::new();
        let root = ui.load_markup(r#"<box style="width: 200; height: 100"><box id="zone" style="width: 100; height: 100" on-drop="open"/></box>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.update(200.0, 100.0);
        let id = window.id();
        let mimes = vec!["text/uri-list".to_string(), "UTF8_STRING".to_string()];
        let feed = |ui: &mut Ui, window: &mut pf::Window, e: pf::Event| {
            let actions = map_event(&e).map(|i| ui.input(i)).unwrap_or_default();
            answer_drag(ui, window, &e);
            actions
        };
        let a = feed(&mut ui, &mut window, pf::Event::DragEnter { window: id, x: 50.0, y: 50.0, mimes });
        assert_eq!(a.iter().map(|a| a.event).collect::<Vec<_>>(), ["drop-enter"]);
        assert_eq!(window.drag_state().unwrap().accepted, Some(("text/uri-list".into(), pf::DragAction::Copy)));
        // outside the zone: refused
        feed(&mut ui, &mut window, pf::Event::DragMove { window: id, x: 150.0, y: 50.0 });
        assert_eq!(window.drag_state().unwrap().accepted, None);
        feed(&mut ui, &mut window, pf::Event::DragMove { window: id, x: 20.0, y: 50.0 });
        // the drop brings the accepted format
        platform.inject_drop(id, 20.0, 50.0, &pf::MimeData::new().with_paths(&["/tmp/a b.txt"]).with_text("x"));
        let events = platform.wait_events(Some(std::time::Duration::ZERO));
        let drop = events.into_iter().find(|e| matches!(e, pf::Event::Drop { .. })).unwrap();
        let a = feed(&mut ui, &mut window, drop);
        assert_eq!((a[0].event, a[0].payload.as_str()), ("drop", Some("/tmp/a b.txt")));
        assert!(outside(&window, -1.0, 5.0) && outside(&window, 5.0, 100.0) && !outside(&window, 199.0, 99.0));
    }

    #[test]
    fn app_windows_take_only_their_events() {
        let mut platform = pf::Platform::headless();
        let ui = |markup: &str| {
            let mut ui = Ui::with_threads(1);
            let root = ui.load_markup(markup).unwrap();
            ui.set_root(root).unwrap();
            ui
        };
        let desc = |w, h| pf::WindowDesc { width: w, height: h, ..Default::default() };
        let mut main = AppWindow::open(&mut platform, &desc(300, 200), ui(r#"<box style="width: 300; height: 200" on-click="main.click"/>"#), None).unwrap();
        let mut tools = AppWindow::open(&mut platform, &desc(100, 100), ui(r#"<box style="width: 100; height: 100" on-click="tools.click"/>"#), Some(&main.renderer)).unwrap();
        for e in platform.wait_events(Some(std::time::Duration::ZERO)) {
            assert!(main.event(&e).is_empty() && tools.event(&e).is_empty());
        }
        assert!(main.draw() && tools.draw());
        assert!(!main.draw() && !tools.draw(), "idle windows do not draw");
        let click = |w: pf::WindowId, pressed| pf::Event::PointerButton { window: w, x: 10.0, y: 10.0, button: pf::MouseButton::Left, pressed, mods: pf::Modifiers::default() };
        let (m, t) = (main.id(), tools.id());
        let mut names = Vec::new();
        for e in [click(t, true), click(t, false), click(m, true), click(m, false)] {
            names.extend(main.event(&e).into_iter().chain(tools.event(&e)).filter(|a| a.event == "click").map(|a| a.name.to_string()));
        }
        assert_eq!(names, ["tools.click", "main.click"]);
        assert!(main.window.last_frame().is_some() && tools.window.last_frame().is_some());
    }

    /// A window whose root asks for a material: the wish goes to the
    /// window, what the window shows goes back to the styles, and the frame
    /// of a transparent window starts from nothing.
    #[test]
    fn the_window_material_follows_the_root_and_the_styles_follow_the_window() {
        let markup = r#"<box id="root"><style>
            :root { width: 100; height: 60; window-material: blur; background-color: #204060 }
            @media (window-material: any) { :root { background-color: #20406080 } }
            </style></box>"#;
        let open = |platform: &mut pf::Platform, transparent: bool| {
            let mut ui = Ui::with_threads(1);
            let root = ui.load_markup(markup).unwrap();
            ui.set_root(root).unwrap();
            let desc = pf::WindowDesc { width: 100, height: 60, transparent, ..Default::default() };
            AppWindow::open(platform, &desc, ui, None).unwrap()
        };
        // draw until the window is idle, as an app's loop does
        fn settle(platform: &mut pf::Platform, w: &mut AppWindow) {
            for _ in 0..6 {
                for e in platform.wait_events(Some(std::time::Duration::ZERO)) {
                    w.event(&e);
                }
                w.draw();
            }
        }
        let middle = |w: &AppWindow| {
            let (pixels, width, _) = w.window.last_frame().unwrap();
            pixels[(30 * width + 50) as usize]
        };
        // a system that can blur what is behind a window
        let mut platform = pf::Platform::headless();
        platform.inject_materials(&[pf::Material::Blur]);
        let mut glass = open(&mut platform, true);
        settle(&mut platform, &mut glass);
        assert_eq!((glass.window.material(), glass.ui.window_material()), (pf::Material::Blur, pf::Material::Blur));
        // half transparent, premultiplied: the desktop's blur shows through
        let p = middle(&glass);
        assert!((p >> 24).abs_diff(0x80) <= 1 && (p & 0xFF).abs_diff(0x30) <= 1, "{p:08X}");
        // a system without materials: the root keeps its plain background
        let mut platform = pf::Platform::headless();
        let mut plain = open(&mut platform, true);
        settle(&mut platform, &mut plain);
        assert_eq!((plain.window.material(), plain.ui.window_material()), (pf::Material::None, pf::Material::None));
        assert_eq!(middle(&plain), 0xFF20_4060);
        // a window that is not transparent shows no material, and starts from black
        let mut platform = pf::Platform::headless();
        platform.inject_materials(&[pf::Material::Blur]);
        let mut opaque = open(&mut platform, false);
        settle(&mut platform, &mut opaque);
        assert_eq!((opaque.window.material(), middle(&opaque)), (pf::Material::None, 0xFF20_4060));
        assert_eq!((clear_color(true), clear_color(false)), (0, 0xFF00_0000));
    }

    /// How the text of a window's last frame is smoothed.
    fn smoothing(w: &mut AppWindow) -> Vec<rf_render::Smoothing> {
        let cmds = &w.ui.display_list().cmds;
        cmds.iter().filter_map(|c| if let rf_render::Cmd::Glyphs { render, .. } = c { Some(render.smoothing) } else { None }).collect()
    }

    #[test]
    fn each_window_draws_lcd_text_for_its_own_screen() {
        use rf_render::Smoothing;
        // (RF_SUBPIXEL would force one layout for every window)
        if std::env::var("RF_SUBPIXEL").is_ok() {
            return;
        }
        let mut platform = pf::Platform::headless();
        let ui = || {
            let mut ui = Ui::with_threads(1);
            let root = ui.load_markup(r##"<box style="width: 200; height: 100; background-color: #ffffff"><text style="color: #000000">Text</text></box>"##).unwrap();
            ui.set_root(root).unwrap();
            ui
        };
        let desc = pf::WindowDesc { width: 200, height: 100, ..Default::default() };
        let mut left = AppWindow::open(&mut platform, &desc, ui(), None).unwrap();
        let mut right = AppWindow::open(&mut platform, &desc, ui(), Some(&left.renderer)).unwrap();
        // two monitors with other stripe layouts
        platform.inject_subpixel(left.id(), pf::Subpixel::Rgb);
        platform.inject_subpixel(right.id(), pf::Subpixel::VerticalBgr);
        assert!(left.draw() && right.draw());
        assert_eq!(smoothing(&mut left), [Smoothing::Lcd(renderfi::SubpixelOrder::Rgb)]);
        assert_eq!(smoothing(&mut right), [Smoothing::Lcd(renderfi::SubpixelOrder::VBgr)]);
        assert!(!left.draw() && !right.draw());
        // one window moves to a screen without stripes: only that one draws again, in gray
        platform.inject_subpixel(right.id(), pf::Subpixel::None);
        assert!(!left.draw(), "the other window's screen did not change");
        assert!(right.draw(), "an idle window draws again when its screen changes");
        assert_eq!(smoothing(&mut right), [Smoothing::Gray]);
        assert_eq!(smoothing(&mut left), [Smoothing::Lcd(renderfi::SubpixelOrder::Rgb)]);
    }
}
