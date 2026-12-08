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
//! - [`FrameClock`]: frames in step with the display (60 to 240 Hz), with
//!   animations at the time the frame is on the screen, and no wake-ups
//!   while nothing animates. `AppWindow` has one; a loop of your own keeps
//!   one per window. [`PresentMode`] (`RF_PRESENT_MODE`): low latency or
//!   least power.
//! - [`run`] and [`App`]: the loop of an app, for native windows and for the
//!   web (where a program cannot own a loop).
//! - [`AppOptions`]: the render thread (`render_thread`, `RF_RENDER_THREAD`;
//!   see [`render_thread`]) and the present mode of a window.
//! - `RF_SHOW_FPS=1`: a small frame rate line in every window.
//! - [`encode_image`]: pixels to an image file in memory (to copy images).
//! - [`cursor_icon`]: the CSS `cursor` under the pointer as a platform cursor.
//! - [`auto_close`]: `RF_AUTOCLOSE_MS`, for checking an app without a person.
//! - [`use_assets`]: the app's asset files (a bundle, or `RF_ASSETS_DIR` with
//!   hot reload), with loads and file changes waking the event loop.
//! - [`ClipboardHost`]: copy, cut and paste of the UI (the keys of the
//!   platform, the edit menu, the primary selection on Linux) through the
//!   window's clipboard. `AppWindow` has one, so this needs no app code.
//! - [`accessibility`], [`update_access`]: the screen
//!   reader bridge (rf-access) of the app; [`AppWindow::update_access`]
//!   gives it each window of an app with several.
//! - [`add_in`]: add-ins, code that joins the app's loop with no line in
//!   the loop ([`AddIn`]): the building blocks above call them by
//!   themselves. [`tools`]: the developer tools as add-ins, with one line
//!   (`rf_app::tools::install(&mut ui)`) or none (`RF_TOOLS=1`): the
//!   profiler (rf-profiler) and the inspector (rf-inspector), each over
//!   the app, in a panel or in its own window, the layout editor, and the
//!   socket of the inspection protocol (rf-inspect) for outside tools.
//!   [`ProfilerFiles`] gives the profiler the desktop's file dialogs.
//! - [`AppWindow::set_zoom`] ([`zoom`]): the window's content larger or
//!   smaller, as a browser's zoom (Ctrl +, Ctrl -, Ctrl 0).
//! - `testing` (the feature `test-driver`): `AppDriver`, an app in its
//!   real window path on the headless platform, as an iPhone, an Android
//!   phone or a desktop runs it, on a test clock.
//! - [`services`], [`wake_services`], [`parent_window`]: desktop services
//!   (rf-services: file dialogs, notifications, single instance, opening
//!   URLs) whose answers wake the event loop.
//!
//! renderfi itself has no OS code; this crate is where the two meet.

/// A note for the developer (a warning of the UI, a renderer that could
/// not start): a line on stderr, or in the browser's console on the web,
/// which has no stderr. On iOS it also goes to the system log
/// (`pf::system_log`): an app started without a console has no stderr.
macro_rules! note {
    ($($arg:tt)*) => {
        $crate::note_line(format_args!($($arg)*))
    };
}

fn note_line(text: std::fmt::Arguments) {
    #[cfg(target_arch = "wasm32")]
    pf::web::log(1, &text.to_string());
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{text}");
    #[cfg(target_os = "ios")]
    pf::system_log(&text.to_string());
}

use renderfi::{Action, Input, Key, Modifiers, PinchPhase, PointerButton, PointerEvent, PointerKind, PointerPhase, ScrollPhase, ScrollSource, Surface, Ui};
pub use rf_access;
pub use rf_services;
use rf_platform as pf;

mod add_in;
mod clipboard;
#[cfg(feature = "tools")]
mod fps;
mod frame_clock;
mod html_files;
mod lifecycle;
pub mod saved;
pub mod render_thread;
mod run;
#[cfg(feature = "test-driver")]
pub mod testing;
#[cfg(any(target_arch = "wasm32", target_os = "ios", test))]
mod web_text;
pub mod zoom;
#[cfg(target_os = "ios")]
mod core_text;
#[cfg(feature = "tools")]
pub mod tools;
// without the `tools` feature: the same names, doing nothing
#[cfg(not(feature = "tools"))]
#[path = "no_tools.rs"]
pub mod tools;
#[cfg(not(feature = "tools"))]
use tools::fps;
pub use add_in::{AddIn, Claims, FrameContext, add_in, add_in_names, claim_add_in_event, remove_add_in, with_add_in};
pub use clipboard::ClipboardHost;
pub use frame_clock::{FrameClock, FrameStats, RATE_SPAN, frame_rate};
pub use lifecycle::LifeStats;
pub use saved::{SavedState, WindowPlacement};
pub use html_files::{FILE_ACTION, HtmlFiles, accept_patterns, dialog_for};
pub use run::{App, Flow, run, run_on, turn};
#[cfg(feature = "tools")]
pub use rf_inspect;
pub use rf_render::gpu::PresentMode;
use render_thread::{Backend, FramePacket, RenderThread, TargetQueue};
use rf_render::gpu::{RenderTargets, TargetRenderer};
#[cfg(feature = "tools")]
pub use rf_inspector;
#[cfg(feature = "tools")]
pub use rf_tool;
pub use tools::OverlayFrame;

/// The GPU backend of this system: Metal on macOS and iOS, Direct3D 12 on
/// Windows, WebGPU on the web, Vulkan elsewhere.
/// Both have the same methods (`rf_render::gpu::Renderer`, `RenderTargets`).
#[cfg(target_vendor = "apple")]
pub use rf_metal::{LayerTarget as GpuTarget, MetalOptions as GpuOptions, MetalRenderer as GpuRenderer};
#[cfg(windows)]
pub use rf_d3d12::{D3d12Options as GpuOptions, D3d12Renderer as GpuRenderer, SwapchainTarget as GpuTarget};
#[cfg(target_arch = "wasm32")]
pub use rf_webgpu::{CanvasTarget as GpuTarget, WebGpuOptions as GpuOptions, WebGpuRenderer as GpuRenderer};
#[cfg(not(any(target_vendor = "apple", windows, target_arch = "wasm32")))]
pub use rf_vulkan::{SwapchainTarget as GpuTarget, VulkanOptions as GpuOptions, VulkanRenderer as GpuRenderer};

/// Name of the GPU API behind [`GpuRenderer`].
pub const GPU_API: &str = if cfg!(target_vendor = "apple") {
    "Metal"
} else if cfg!(windows) {
    "Direct3D 12"
} else if cfg!(target_arch = "wasm32") {
    "WebGPU"
} else {
    "Vulkan"
};
/// The kind of renderer that [`GpuRenderer`] is.
pub const GPU_KIND: RendererKind = if cfg!(target_vendor = "apple") {
    RendererKind::Metal
} else if cfg!(windows) {
    RendererKind::D3d12
} else if cfg!(target_arch = "wasm32") {
    RendererKind::WebGpu
} else {
    RendererKind::Vulkan
};

/// The pass that app code gets to fill a render target
/// ([`RenderTargets::set_target_renderer`]) on this system's GPU backend.
pub use render_thread::GpuPass;

/// The native handles of a [`GpuPass`] with the same fields on every
/// backend, for bindings that cannot name the backend's own type (the C
/// API). A field the backend does not have is 0. Pointers are numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NativePass {
    /// Vulkan: `VkInstance` and `VkPhysicalDevice`; the queue family.
    pub instance: usize,
    pub physical_device: usize,
    pub queue_family: u32,
    /// `VkDevice`, `ID3D12Device*` or `id<MTLDevice>`.
    pub device: usize,
    /// Direct3D 12: the `ID3D12CommandQueue*`.
    pub queue: usize,
    /// `VkCommandBuffer` (recording), `ID3D12GraphicsCommandList*` or `id<MTLCommandBuffer>`.
    pub command_buffer: usize,
    /// `VkImage`, `ID3D12Resource*`, `id<MTLTexture>`, or the WebGPU texture's handle.
    pub image: u64,
    /// `VkImageView` of the first mip level, the render target view (a CPU
    /// descriptor handle) on Direct3D 12, or the WebGPU view's handle.
    pub view: u64,
    /// `VkFormat`, `DXGI_FORMAT` or `MTLPixelFormat`.
    pub format: i64,
    pub width: u32,
    pub height: u32,
    pub frame_index: u32,
    pub frames_in_flight: u32,
}

#[cfg(not(any(target_vendor = "apple", windows, target_arch = "wasm32")))]
impl From<&GpuPass> for NativePass {
    fn from(p: &GpuPass) -> NativePass {
        NativePass {
            instance: p.instance as usize,
            physical_device: p.physical_device as usize,
            queue_family: p.queue_family,
            device: p.device as usize,
            command_buffer: p.command_buffer as usize,
            image: p.image,
            view: p.view,
            format: p.format as i64,
            width: p.width,
            height: p.height,
            frame_index: p.frame_index,
            frames_in_flight: p.frames_in_flight,
            ..NativePass::default()
        }
    }
}

#[cfg(windows)]
impl From<&GpuPass> for NativePass {
    fn from(p: &GpuPass) -> NativePass {
        NativePass {
            device: p.device as usize,
            queue: p.queue as usize,
            command_buffer: p.command_list as usize,
            image: p.resource as u64,
            view: p.render_target_view as u64,
            format: p.format as i64,
            width: p.width,
            height: p.height,
            frame_index: p.frame_index,
            frames_in_flight: p.frames_in_flight,
            ..NativePass::default()
        }
    }
}

#[cfg(target_vendor = "apple")]
impl From<&GpuPass> for NativePass {
    fn from(p: &GpuPass) -> NativePass {
        NativePass {
            device: p.device as usize,
            command_buffer: p.command_buffer as usize,
            image: p.texture as u64,
            format: p.pixel_format as i64,
            width: p.width,
            height: p.height,
            frame_index: p.frame_index,
            frames_in_flight: p.frames_in_flight,
            ..NativePass::default()
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl From<&GpuPass> for NativePass {
    fn from(p: &GpuPass) -> NativePass {
        NativePass { image: p.texture as u64, view: p.view as u64, width: p.width, height: p.height, frames_in_flight: 1, ..NativePass::default() }
    }
}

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
    /// The window's frames in step with its display.
    pub clock: FrameClock,
    /// Copy and paste of the UI through the window's clipboard.
    pub clipboard: ClipboardHost,
    last_cursor: pf::CursorIcon,
    /// The system's locales as last given to the UI (`pf::locales_serial`).
    locales_serial: u64,
    /// The window's life: shown, the app frozen, online (lifecycle.rs).
    life: lifecycle::Life,
    /// The UI's own color scheme as last given to the platform
    /// (`Ui::chosen_color_scheme`, `Platform::set_preferred_dark`).
    scheme_given: Option<renderfi::ColorScheme>,
    /// The last [`AppWindow::draw`] that drew gave the display a frame
    /// (the GPU did not leave it out).
    presented: bool,
    /// The zoom of the content ([`AppWindow::set_zoom`]).
    zoom: f32,
    /// What keeps its place after a change of the zoom, until the next
    /// layout.
    anchor: Option<zoom::Anchor>,
}

/// How a window draws. [`AppOptions::from_env`] reads the environment, so
/// a user can try the other way without a new build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppOptions {
    /// Draw on a render thread: the UI thread makes the display list and
    /// hands it over; recording, the GPU work and the present (or the CPU
    /// rasterizer) run on the other thread. See [`render_thread`] for the
    /// rules. Off by default. [`AppOptions::from_env`] takes it from
    /// `RF_RENDER_THREAD`.
    pub render_thread: bool,
    /// How frames go to the display. `None`: vsync.
    /// [`AppOptions::from_env`] takes it from `RF_PRESENT_MODE`
    /// (`low-latency`, `vsync` or `immediate`).
    pub present_mode: Option<PresentMode>,
    /// At most this many frames per second while only an animation asks
    /// for frames; input still gets every display frame
    /// ([`FrameClock::set_max_fps`]). `None`: `RF_MAX_FPS`, else the cap
    /// of the device profile (60 on a small device,
    /// `rf_render::gpu::ProfileSettings::max_frame_rate`), else every frame
    /// the display has.
    pub max_animation_fps: Option<u32>,
}

impl Default for AppOptions {
    /// No render thread and the default present mode. This reads no
    /// environment variable: see [`AppOptions::from_env`].
    fn default() -> AppOptions {
        AppOptions { render_thread: false, present_mode: None, max_animation_fps: None }
    }
}

impl AppOptions {
    /// The options the environment asks for: `RF_RENDER_THREAD` and
    /// `RF_PRESENT_MODE`, else the defaults. [`AppWindow::open`] uses
    /// it, so the variables work in every app that does not set options
    /// of its own.
    pub fn from_env() -> AppOptions {
        AppOptions { render_thread: rf_util::env::on("RF_RENDER_THREAD"), present_mode: rf_util::env::parsed("RF_PRESENT_MODE", PresentMode::parse), max_animation_fps: None }
    }

    /// The present mode to use: the one set, else vsync. The frame clock
    /// paces the frames; vsync also holds the rate at the display's when
    /// the clock cannot (a window system that does not report its
    /// frames), so a window never draws more frames than the display shows.
    pub fn present_mode(&self) -> PresentMode {
        self.present_mode.unwrap_or(PresentMode::Vsync)
    }
}

impl<U: WindowUi> AppWindow<U> {
    /// Opens a window that shows `ui`. `share`: a renderer of another
    /// window, to use the same GPU device (`None` for the first window).
    pub fn open(platform: &mut pf::Platform, desc: &pf::WindowDesc, ui: U, share: Option<&Renderer>) -> Result<AppWindow<U>, pf::Error> {
        AppWindow::open_with(platform, desc, ui, share, &AppOptions::from_env())
    }

    /// [`AppWindow::open`] with the way the window draws ([`AppOptions`]:
    /// a render thread, the present mode).
    pub fn open_with(platform: &mut pf::Platform, desc: &pf::WindowDesc, ui: U, share: Option<&Renderer>, options: &AppOptions) -> Result<AppWindow<U>, pf::Error> {
        let window = platform.create_window(desc)?;
        let renderer = match share {
            Some(r) => r.for_window(&window),
            None => Renderer::new(&window),
        };
        // (asked now: the renderer may move to a render thread)
        let profile_fps = renderer.profile_settings().and_then(|p| p.max_frame_rate);
        let renderer = renderer.with_options(platform, ui.ui().render_threads(), options);
        let mut opened = AppWindow::assemble(platform, window, renderer, desc, ui);
        if options.max_animation_fps.is_some() {
            opened.clock.set_max_fps(options.max_animation_fps);
        } else if opened.clock.max_fps().is_none() {
            // neither the app nor `RF_MAX_FPS` set a cap: the device profile's (a small device: 60)
            opened.clock.set_max_fps(profile_fps);
        }
        Ok(opened)
    }

    /// [`AppWindow::open`] for a window the caller made, with the renderer
    /// it picked (the CPU one, when the app asks for it). The renderer
    /// gets the default [`AppOptions`] (the environment's).
    pub fn with_renderer(platform: &pf::Platform, window: pf::Window, renderer: Renderer, desc: &pf::WindowDesc, ui: U) -> AppWindow<U> {
        let renderer = renderer.with_options(platform, ui.ui().render_threads(), &AppOptions::from_env());
        AppWindow::assemble(platform, window, renderer, desc, ui)
    }

    fn assemble(platform: &pf::Platform, window: pf::Window, renderer: Renderer, desc: &pf::WindowDesc, mut ui: U) -> AppWindow<U> {
        apply_appearance(ui.ui_mut(), &platform.appearance());
        let locales_serial = apply_locales(ui.ui_mut(), Some(platform));
        ui.ui_mut().set_primary_selection(has_primary_selection(platform));
        let life = lifecycle::Life::new(platform.online());
        ui.ui_mut().set_page_state(life.page());
        AppWindow {
            renderer,
            window,
            ui,
            force: true,
            title: desc.title.clone(),
            focused: false,
            clock: FrameClock::new(),
            clipboard: ClipboardHost::new(),
            last_cursor: pf::CursorIcon::Default,
            locales_serial,
            life,
            scheme_given: None,
            presented: false,
            zoom: 1.0,
            anchor: None,
        }
    }

    pub fn id(&self) -> pf::WindowId {
        self.window.id()
    }

    /// The zoom of the window's content, as a browser's zoom: 1 is 100 %.
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Make the window's content larger or smaller, as a browser's zoom
    /// does (1.5: 150 %). The layout gets the window's size divided by the
    /// zoom, in CSS px (`@media (width)` follows), the frame is drawn at
    /// the window's scale times the zoom (`@media (resolution)` follows),
    /// and text is rasterized again at that scale, so it stays sharp. Input
    /// positions, the input method's caret, the autofill fields and the
    /// screen reader's boxes are converted on the way. The focused node,
    /// or else the content at the top of the scroll container in the middle
    /// of the window, keeps its place. Taken in [`zoom::RANGE`] (25 % to
    /// 500 %). Draws again at the next [`AppWindow::draw`].
    ///
    /// The developer tools over the app and the frame rate line are part
    /// of the content: they zoom too. Keeping the zoom for the next start
    /// is the app's choice ([`SavedState`] can hold it). [`zoom::shortcut`]
    /// gives the browser's keys, [`zoom::step_in`] and [`zoom::step_out`]
    /// its steps.
    pub fn set_zoom(&mut self, zoom: f32) {
        let zoom = zoom::clamp(zoom);
        if zoom == self.zoom {
            return;
        }
        if self.anchor.is_none() {
            let (w, h, _) = self.window.size();
            self.anchor = zoom::Anchor::capture(self.ui.ui(), (w as f32 / self.zoom, h as f32 / self.zoom));
        }
        self.zoom = zoom;
        self.force = true;
        self.window.request_redraw();
    }

    /// A point of the UI (CSS px, as `Ui::screen_rect` gives) in window
    /// units (logical pixels, as `WindowDesc` and `pf::Popup::anchor` take):
    /// times the zoom. For a popup window at a node of the UI.
    pub fn to_window(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.zoom, y * self.zoom)
    }

    /// A point in window units (a position of a window event) in the CSS
    /// px of the UI: divided by the zoom. [`AppWindow::event`] does this
    /// for the events it gives the UI.
    pub fn to_css(&self, x: f32, y: f32) -> (f32, f32) {
        (x / self.zoom, y / self.zoom)
    }

    /// The scale the UI is drawn at: device pixels per CSS px, the
    /// window's scale times the zoom.
    pub fn css_scale(&self) -> f32 {
        self.window.scale() * self.zoom
    }

    /// Gives one event to the UI and returns its actions: input, drags
    /// from other apps (accepted or refused for the node under the
    /// pointer), pasted text for a text field or a code editor, and a
    /// frame after a resize. Copy, cut and paste go through the window's
    /// clipboard ([`ClipboardHost`]). Events of other windows are ignored.
    /// Quit, close and app shortcuts are the app's: look at the event first.
    ///
    /// Every action comes from [`WindowUi::input`] (pasted text, autofill
    /// and the end of a drag out of the window too, as `Input`s), and
    /// this returns what that returned, nothing else.
    pub fn event(&mut self, event: &pf::Event) -> Vec<Action> {
        // the window's life and the app's (`env.visible`, `env.online`)
        if let pf::Event::Lifecycle { window, change } = event {
            if *window == self.id() || *window == pf::WindowId::APP {
                self.lifecycle(*change);
            }
            return Vec::new();
        }
        // positions in the CSS px of the UI (the zoom): for the UI and for
        // the add-ins over it, which zoom with it
        let raw = event;
        let zoomed = zoom::event(event, self.zoom);
        let event = &*zoomed;
        // (the frame events of the window are the clock's, and the events
        // the add-ins take)
        if self.clock.event(self.id(), event) || event.window() != self.id() {
            return Vec::new();
        }
        // pasted text, through the app's input code as all input
        if let Some(paste) = self.clipboard.paste_input(event) {
            return self.ui.input(paste);
        }
        let editing = self.ui.ui().editing();
        let actions = self.ui_event(event, raw);
        self.clipboard.serve(&mut self.window, self.ui.ui_mut());
        // a tap on a text field: text input goes on at once, not after the
        // next frame, so the web page can show the on-screen keyboard while
        // it still handles the tap (browsers allow it only then). And where
        // the system's own field of autofill takes the keys (the web, iOS),
        // a move of the edited field (Tab, a click) moves that field at
        // once: the next key, typed before the next frame, goes to the
        // field that is edited now.
        let moved = || self.window.takes_autofill() && self.ui.ui().editing() != editing;
        if matches!(event, pf::Event::Pointer { phase: pf::PointerPhase::Up, .. }) || moved() {
            follow_text_input(self.ui.ui_mut(), &mut self.window, self.zoom);
        }
        actions
    }

    /// `event` with its positions in CSS px; `raw`: as the window gave it.
    fn ui_event(&mut self, event: &pf::Event, raw: &pf::Event) -> Vec<Action> {
        match event {
            pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => {
                self.force = true;
                Vec::new()
            }
            pf::Event::Focused { focused, .. } => {
                self.focused = *focused;
                self.life.focused = *focused;
                let page = self.life.page();
                self.ui.ui_mut().set_page_state(page);
                Vec::new()
            }
            pf::Event::Key { key, pressed, mods, .. } => {
                // a lone modifier has no UI key: tell the UI anyway (drags read it)
                self.ui.ui_mut().set_modifiers(key_mods(key, *pressed, *mods));
                map_event(event).map(|i| self.ui.input(i)).unwrap_or_default()
            }
            // typed text only goes to a node that takes it (Ui::takes_text)
            pf::Event::Text { .. } if !self.ui.ui().takes_text() => Vec::new(),
            _ => {
                let mut actions = map_event(event).map(|i| self.ui.input(i)).unwrap_or_default();
                answer_drag(self.ui.ui(), &mut self.window, event);
                // a drag inside the app that leaves the window goes on as a
                // drag of the system: to the app's other windows, or other
                // apps. The UI's drag ends with a cancel (its "drag-cancel").
                // (the window's edges are in window units)
                if let pf::Event::PointerMoved { x, y, .. } = raw
                    && start_drag_out_of_window(self.ui.ui(), &mut self.window, *x, *y)
                {
                    actions.extend(self.ui.input(Input::PointerCancel));
                }
                actions
            }
        }
    }

    /// Updates the UI and draws when the picture changed (or `force` is
    /// set). Then the cursor and the input method follow the UI. Returns
    /// true when it drew. An idle window costs nothing. A window that is
    /// not ready yet (a Wayland popup waiting for its parent's first frame,
    /// `Window::is_ready`) does not draw; its `Resized` comes later.
    ///
    /// Call it once per turn of the loop, after the events. Frames follow
    /// the display ([`FrameClock`]): while the last frame is on its way to
    /// the screen, nothing is updated or drawn here; the display's next
    /// frame event wakes the loop, and this call then makes the frame
    /// with all the input that came meanwhile.
    ///
    /// The UI's add-ins ([`add_in`], the developer tools) get their turn
    /// in the clock's `begin` and draw over the app.
    pub fn draw(&mut self) -> bool {
        if !self.window.is_ready() {
            return false;
        }
        if !self.life.shown() {
            // Hidden (minimized, covered, the app frozen): like a page in a
            // background tab, no frames and no GPU work. What woke the loop
            // (a network answer, a timer of the app) still updates the UI,
            // so its signals and actions go on; nothing is drawn.
            self.hidden_turn();
            return false;
        }
        // what the app, the tools or a timer asked of the clipboard
        self.clipboard.serve(&mut self.window, self.ui.ui_mut());
        // the user changed the system's languages or regional format
        // (the UI draws again when that changed what it shows)
        let platform = self.window.platform();
        if platform.as_ref().map_or_else(pf::locales_serial, |p| p.locales_serial()) != self.locales_serial {
            self.locales_serial = apply_locales(self.ui.ui_mut(), platform.as_ref());
        }
        // the app chose a color scheme (Ui::set_preferred_color_scheme,
        // rfSetPreferredColorScheme): the system's dialogs and menus follow
        let scheme = self.ui.ui().chosen_color_scheme();
        if scheme != self.scheme_given {
            self.scheme_given = scheme;
            if let Some(platform) = self.window.platform() {
                platform.set_preferred_dark(scheme.map(|s| s == renderfi::ColorScheme::Dark));
            }
        }
        // the frame rate overlay says "idle" once frames stopped (one frame)
        self.force |= fps::idle_due(self.id());
        if !self.clock.begin(&mut self.window, &mut self.renderer, self.ui.ui_mut()) {
            return false; // the display (or the render thread) is not ready for a frame
        }
        let (pw, ph) = self.window.physical_size();
        // device pixels per CSS px: the window's, times the zoom
        let scale = self.window.scale() * self.zoom;
        let (w, h) = (pw as f32 / scale, ph as f32 / scale);
        let ui = self.ui.ui_mut();
        // before asking the UI: a window moved to another screen draws again
        follow_screen(ui, &self.window);
        // (before the update: `@media (resolution)` sees a new zoom in the
        // same frame)
        ui.set_pixel_scale(scale);
        let platform = self.window.platform();
        // env(device-tilt-*): the sensor's last reading (the UI smooths it)
        if let Some(p) = &platform {
            follow_tilt(ui, p);
        }
        // what the GPU found behind the glass of the last frames
        follow_glass(ui, &mut self.renderer);
        let mut changed = ui.needs_render(w, h);
        // a new zoom: what was in view stays in view
        if let Some(anchor) = self.anchor.take()
            && anchor.restore(ui)
        {
            ui.needs_render(w, h);
            changed = true;
        }
        // the motion sensor runs only while a style reads the tilt
        if let Some(p) = &platform {
            p.want_device_tilt(self.window.id(), ui.device_tilt_wanted());
        }
        {
            rf_trace::zone!("app.after_update");
            changed |= self.ui.after_update();
        }
        let drew = changed || self.force;
        if drew {
            self.force = false;
            let ui = self.ui.ui_mut();
            if let Err(e) = self.renderer.draw(ui, &mut self.window, pw, ph, scale) {
                note!("render failed: {e}");
            }
            rf_trace::zone!("app.follow");
            follow_ui(ui, &mut self.window, &mut self.last_cursor, self.zoom);
        }
        self.clock.end(&mut self.window, &mut self.renderer, self.ui.ui(), drew);
        // a frame that the GPU could not show is drawn again, and so is
        // one that left new pictures for later (its upload budget)
        let skipped = self.renderer.take_skipped();
        self.presented = drew && !skipped;
        self.force |= skipped || self.renderer.images_waiting();
        drew
    }

    /// True when the last [`AppWindow::draw`] that returned true gave the
    /// display a frame: false when the GPU had no image in time and left
    /// the frame out (it is drawn again). A frame rate counts these frames.
    pub fn presented(&self) -> bool {
        self.presented
    }

    /// At most `fps` frames per second while only an animation asks for
    /// frames ([`FrameClock::set_max_fps`]); `None`: every display frame.
    pub fn set_max_animation_fps(&mut self, fps: Option<u32>) {
        self.clock.set_max_fps(fps);
    }

    /// How long the loop may sleep for this window: until the next frame
    /// of an animated image or a waiting scroll snap, or what the UI's
    /// surroundings need (`WindowUi::timeout`), else `None` (until an
    /// event). Running animations need no timer: the display's frame
    /// events wake the loop ([`FrameClock`]), and a frame event that the
    /// display does not send in time is given by the platform itself, a
    /// few display frames late (`rf_platform::Window::request_frame`).
    pub fn timeout(&self) -> Option<std::time::Duration> {
        if !self.life.shown() {
            // no frames while hidden; the app's own timers slow down to
            // one wake-up a second at most, as in a background tab
            return self.ui.timeout().map(|t| t.max(lifecycle::HIDDEN_TIMER_MIN));
        }
        let ui = self.ui.ui();
        [self.clock.timeout(), self.clock.ui_timeout(ui.next_frame_in()), self.ui.timeout(), fps::wake_in(self.id())].into_iter().flatten().min()
    }

    /// This window's key in the app's screen reader bridge.
    pub fn access_key(&self) -> rf_access::WindowKey {
        self.id().0
    }

    /// What a screen reader asked of this window (press, set a value...):
    /// each request goes to [`WindowUi::input`] as `Input::Access`, as a
    /// click or a key does, and this returns what that returned (handle it
    /// like what [`AppWindow::event`] returns). Its copy, cut and paste go
    /// through the window's clipboard, as the keys do.
    pub fn access_actions(&mut self, access: &mut rf_access::Bridge) -> Vec<Action> {
        rf_trace::zone!("app.access");
        let mut out = Vec::new();
        for request in access.window(self.access_key()).requests() {
            out.extend(self.ui.input(Input::Access(request)));
        }
        self.clipboard.serve(&mut self.window, self.ui.ui_mut());
        out
    }

    /// After [`AppWindow::draw`] (`drew`: what it returned): this window's
    /// title, focus, place and tree for the app's one screen reader
    /// bridge, where it is one frame. Costs nothing while no screen reader
    /// runs.
    pub fn update_access(&self, access: &mut rf_access::Bridge, drew: bool) {
        rf_trace::zone!("app.access");
        let active = access.is_active();
        let mut w = access.window(self.access_key());
        w.set_window(&self.title, self.focused);
        w.set_native(native_window(&self.window));
        if active {
            // (the boxes of the tree are in CSS px: at the zoom's scale)
            w.set_geometry(self.window.screen_position(), self.css_scale());
            w.update(self.ui.ui(), drew);
        }
    }

    /// The window closes: its frame leaves the bridge.
    pub fn close_access(&self, access: &mut rf_access::Bridge) {
        access.window(self.access_key()).close();
    }
}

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

/// The input method follows the UI: on while a field takes text, with the
/// field's keyboard hints (`Ui::text_input_hints`) given first, so the
/// keyboard on the screen comes up as the field wants it. Where the system
/// fills forms in (iOS, Android, the web), the form around the field comes before
/// that (`Ui::autofill_form`): the system's own field for the edited one
/// takes the keyboard then.
fn follow_text_input(ui: &mut Ui, window: &mut pf::Window, zoom: f32) {
    if window.takes_autofill() {
        window.set_autofill(&zoom::form(ui.autofill_form(), zoom));
    }
    // the UI kept a composition itself (its field lost the focus): the
    // input method drops its own, so it does not commit it a second time
    if ui.take_ime_reset() {
        window.reset_ime();
    }
    let hints = ui.text_input_hints();
    if let Some(h) = &hints {
        window.set_text_input(h);
    }
    window.set_ime_allowed(hints.is_some());
}

/// After a window was drawn: its input method, cursor and warnings follow
/// the UI. `zoom`: the window's ([`AppWindow::set_zoom`]); the caret's
/// box goes to the window in window units.
pub(crate) fn follow_ui(ui: &mut Ui, window: &mut pf::Window, last_cursor: &mut pf::CursorIcon, zoom: f32) {
    follow_text_input(ui, window, zoom);
    if let Some(r) = ui.ime_area() {
        window.set_ime_cursor_area(r.x * zoom, r.y * zoom, r.width * zoom, r.height * zoom);
    }
    let cursor = cursor_icon(ui);
    if cursor != *last_cursor {
        window.set_cursor(cursor);
        *last_cursor = cursor;
    }
    for w in ui.take_warnings() {
        note!("warning: {w}");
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
    /// `rf-webgpu`: a browser.
    WebGpu,
    /// fatmap on the CPU: works everywhere, also without a GPU (when the
    /// build has it: the feature `cpu-renderer`, never on the web).
    Cpu,
}

impl RendererKind {
    /// From a name: the values of `RF_RENDERER`.
    pub fn parse(name: &str) -> Option<RendererKind> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "vulkan" => RendererKind::Vulkan,
            "metal" => RendererKind::Metal,
            "d3d12" => RendererKind::D3d12,
            "webgpu" => RendererKind::WebGpu,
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
    /// | a browser | WebGPU (the web build has no CPU renderer) |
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
            (Some(WebGpu), _) | (None, pf::RawHandle::Web) => &[WebGpu, Cpu],
            (None, pf::RawHandle::Wayland { .. } | pf::RawHandle::Xlib { .. } | pf::RawHandle::AndroidNdk { .. }) => &[Vulkan, Cpu],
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
/// `Renderer::try_new` and in the `match`es below. The choice itself is
/// [`RendererKind::order`].
pub enum Renderer {
    /// [`GpuRenderer`]: Vulkan or Metal.
    Gpu { gpu: Box<GpuRenderer>, target: GpuTarget },
    Cpu(CpuTarget),
    /// One of the two on a render thread ([`AppOptions::render_thread`],
    /// [`render_thread`]). `cpu` is the CPU renderer's side on the UI
    /// thread: the window's pixels while no frame is in work.
    Threaded {
        thread: Box<RenderThread>,
        cpu: CpuTarget,
        /// What the last frames of the thread ask for.
        redo: Redo,
    },
}

/// What a frame of the render thread asks for: draw again.
#[derive(Clone, Debug, Default)]
pub struct Redo {
    /// A frame could not be shown: draw it again.
    skipped: bool,
    /// The last frame left new pictures for later (the upload budget).
    waiting: bool,
    /// What the frames found behind their glass, for the UI.
    glass: Vec<rf_render::GlassStats>,
    /// A frame the GPU has not finished yet measures glass.
    glass_pending: bool,
}

/// The render targets of a window's GPU renderer, wherever it runs:
/// [`Renderer::targets`]. It is [`RenderTargets`] like the GPU renderer
/// itself. On a render thread the calls are kept and made there, in
/// order, before the window's next frame is drawn.
pub enum Targets<'a> {
    Direct(&'a mut GpuRenderer),
    Queued(&'a mut TargetQueue),
}

impl RenderTargets for Targets<'_> {
    type Error = String;
    type Pass = GpuPass;

    fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), String> {
        match self {
            Targets::Direct(gpu) => gpu.create_target(name, width, height).map_err(|e| e.to_string()),
            Targets::Queued(q) => q.create_target(name, width, height),
        }
    }
    fn destroy_target(&mut self, name: &str) {
        match self {
            Targets::Direct(gpu) => gpu.destroy_target(name),
            Targets::Queued(q) => q.destroy_target(name),
        }
    }
    fn target_size(&self, name: &str) -> Option<(u32, u32)> {
        match self {
            Targets::Direct(gpu) => gpu.target_size(name),
            Targets::Queued(q) => q.target_size(name),
        }
    }
    fn mark_target_dirty(&mut self, name: &str) {
        match self {
            Targets::Direct(gpu) => gpu.mark_target_dirty(name),
            Targets::Queued(q) => q.mark_target_dirty(name),
        }
    }
    fn render_to_target(&mut self, name: &str, list: &renderfi::DisplayList, fonts: &renderfi::FontCollection, scale: f32, clear: u32) -> Result<(), String> {
        match self {
            Targets::Direct(gpu) => gpu.render_to_target(name, list, fonts, scale, clear).map_err(|e| e.to_string()),
            Targets::Queued(q) => q.render_to_target(name, list, fonts, scale, clear),
        }
    }
    fn set_target_scene(&mut self, name: &str, scene: rf_render::scene3d::Scene3d) {
        match self {
            Targets::Direct(gpu) => gpu.set_target_scene(name, scene),
            Targets::Queued(q) => q.set_target_scene(name, scene),
        }
    }
    fn set_target_renderer(&mut self, name: &str, renderer: Option<TargetRenderer<GpuPass>>) {
        match self {
            Targets::Direct(gpu) => gpu.set_target_renderer(name, renderer),
            Targets::Queued(q) => q.set_target_renderer(name, renderer),
        }
    }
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
    /// The surface for a frame of `pw x ph` pixels: the kept one, or a
    /// new one when the size changed (then nothing is kept).
    fn surface_for(&mut self, pw: u32, ph: u32) -> &mut Surface {
        if self.surface.as_ref().is_none_or(|s| s.width() != pw || s.height() != ph) {
            self.surface = Some(Surface::new(pw.max(1), ph.max(1)));
            self.composed = None;
        }
        self.surface.as_mut().expect("made above")
    }

    /// Show the frame in `surface` (its changes are in `damage`), with the
    /// tools' overlays on top.
    fn show(&mut self, overlays: Vec<OverlayFrame>, window: &mut pf::Window, scale: f32) -> Result<(), String> {
        // The web build has no CPU renderer (it draws with WebGPU only, see
        // docs/platforms/web.md), and a native build may leave it out (the
        // feature `cpu-renderer`): there is nothing to show.
        if !rf_render::CPU_RENDERER {
            return Err(NO_CPU_RENDERER.into());
        }
        let Some(s) = self.surface.as_ref() else { return Ok(()) };
        let (pw, ph) = (s.width(), s.height());
        if overlays.is_empty() {
            if self.composed.take().is_some() {
                // the overlay went away: the window still shows it
                self.damage.clear();
                self.damage.push(renderfi::PixelRect::new(0, 0, pw as i32, ph as i32));
            }
            self.window_damage.clear();
            self.window_damage.extend(self.damage.iter().map(|r| pf::DamageRect { x: r.x0 as u32, y: r.y0 as u32, width: r.width() as u32, height: r.height() as u32 }));
            let (pixels, stride) = s.pixels();
            rf_trace::zone!("cpu.present");
            return window.present_damaged(pixels, pw, ph, stride, &self.window_damage).map_err(|e| e.to_string());
        }
        // Tools draw over a copy: the app's frame stays as it is, and
        // the app's render time is the same with and without a tool.
        let composed = self.composed.get_or_insert_with(|| Surface::new(pw.max(1), ph.max(1)));
        composed.copy_rect(s, renderfi::PixelRect::new(0, 0, pw as i32, ph as i32));
        for OverlayFrame { ui: viewer, mut lane } in overlays {
            let _lane = lane.enter();
            rf_trace::zone!("tool.draw");
            #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
            viewer.render_over(composed, scale);
            #[cfg(not(all(feature = "cpu-renderer", not(target_arch = "wasm32"))))]
            let _ = (viewer, scale);
        }
        let (pixels, stride) = composed.pixels();
        rf_trace::zone!("cpu.present");
        window.present(pixels, pw, ph, stride).map_err(|e| e.to_string())
    }
}

impl CpuTarget {
    /// The boxes of the window that the last frame drew again, in device
    /// pixels. One box for the whole window after a full frame.
    pub fn damage(&self) -> &[renderfi::PixelRect] {
        &self.damage
    }
}

/// The error of a window that has no renderer: no GPU renderer could
/// start, and this build has no CPU renderer to fall back to.
pub const NO_CPU_RENDERER: &str = if cfg!(target_arch = "wasm32") {
    "this build has no CPU renderer: the web needs WebGPU"
} else {
    "no usable GPU, and this build has no CPU renderer to fall back to (turn on the Cargo feature `cpu-renderer` of rf-app)"
};

impl Renderer {
    /// The CPU renderer (fatmap). It works for every window. Without the
    /// feature `cpu-renderer` (and on the web) it draws nothing: each
    /// frame fails with [`NO_CPU_RENDERER`].
    pub fn cpu() -> Renderer {
        Renderer::Cpu(CpuTarget::default())
    }

    /// The boxes of the window that the last frame drew again, in device
    /// pixels: the damage of the CPU renderer. `None` for a GPU renderer,
    /// which draws every frame in full for now.
    pub fn damage(&self) -> Option<&[renderfi::PixelRect]> {
        match self {
            Renderer::Cpu(cpu) => Some(cpu.damage()),
            Renderer::Threaded { thread, cpu, .. } if !thread.is_gpu => Some(cpu.damage()),
            Renderer::Gpu { .. } | Renderer::Threaded { .. } => None,
        }
    }

    /// True when the GPU draws (here or on a render thread).
    pub fn is_gpu(&self) -> bool {
        match self {
            Renderer::Gpu { .. } => true,
            Renderer::Cpu(..) => false,
            Renderer::Threaded { thread, .. } => thread.is_gpu,
        }
    }

    /// Apply the options of a window: the present mode, and the move to a
    /// render thread when they ask for one. `cpu_threads`: the thread
    /// count of the CPU rasterizer (`Ui::render_threads`). On the headless
    /// backend the render thread's work runs on the calling thread, at
    /// once, so tests see the same thing every time.
    pub fn with_options(mut self, platform: &pf::Platform, cpu_threads: u32, options: &AppOptions) -> Renderer {
        self.set_present_mode(options.present_mode());
        if !options.render_thread {
            return self;
        }
        let name = self.name();
        let backend = match self {
            Renderer::Gpu { gpu, target } => Backend::Gpu { gpu, target },
            #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
            Renderer::Cpu(..) => Backend::Cpu(Box::new(rf_render::FatmapRenderer::new(cpu_threads))),
            // the web build (and a build without `cpu-renderer`) has no CPU renderer to move
            #[cfg(not(all(feature = "cpu-renderer", not(target_arch = "wasm32"))))]
            cpu @ Renderer::Cpu(..) => {
                let _ = cpu_threads;
                return cpu;
            }
            threaded @ Renderer::Threaded { .. } => return threaded,
        };
        // (the web has no threads: the work runs here too)
        let inline = platform.backend() == pf::Backend::Headless || cfg!(target_arch = "wasm32");
        let thread = RenderThread::start(backend, name, platform.waker(), inline);
        Renderer::Threaded { thread: Box::new(thread), cpu: CpuTarget::default(), redo: Redo::default() }
    }

    /// How frames go to the display (a GPU renderer; the CPU renderer has
    /// one way). [`Renderer::new`] sets low latency, or `RF_PRESENT_MODE`.
    pub fn set_present_mode(&mut self, mode: PresentMode) {
        match self {
            Renderer::Gpu { target, .. } => target.set_present_mode(mode),
            Renderer::Cpu(..) => {}
            Renderer::Threaded { thread, .. } => {
                thread.call(move |b| {
                    // (without the CPU renderer the backend is always the GPU)
                    #[cfg_attr(not(all(feature = "cpu-renderer", not(target_arch = "wasm32"))), allow(irrefutable_let_patterns))]
                    if let Backend::Gpu { target, .. } = b {
                        target.set_present_mode(mode);
                    }
                });
            }
        }
    }

    /// The render targets of the GPU renderer, for 3D views, cached UI
    /// and custom renderers: `None` on the CPU renderer. Use this, not
    /// [`Renderer::gpu`], so the app also works with a render thread
    /// (see [`Targets`], and [`render_thread`] for what a custom renderer
    /// may touch).
    pub fn targets(&mut self) -> Option<Targets<'_>> {
        match self {
            Renderer::Gpu { gpu, .. } => Some(Targets::Direct(gpu)),
            Renderer::Cpu(..) => None,
            Renderer::Threaded { thread, .. } => thread.is_gpu.then_some(Targets::Queued(&mut thread.targets)),
        }
    }

    /// True while no new frame may start: a render thread has its one
    /// frame of lead already. Always false without a render thread.
    pub fn busy(&self) -> bool {
        matches!(self, Renderer::Threaded { thread, .. } if thread.busy())
    }

    /// What the GPU found behind the glass of the frames it finished
    /// since the last call (`GpuRenderer::take_glass_stats`), for
    /// `Ui::set_glass_stats`: [`follow_glass`] does that. Never waits. The
    /// CPU renderer without a render thread gives them to the UI itself.
    pub fn take_glass_stats(&mut self) -> Vec<rf_render::GlassStats> {
        match self {
            Renderer::Gpu { gpu, .. } => gpu.take_glass_stats(),
            Renderer::Cpu(..) => Vec::new(),
            Renderer::Threaded { thread, redo, .. } => {
                // the last frame's numbers, once the GPU finished it (the
                // render thread is idle: the call is short)
                if redo.glass_pending
                    && !thread.busy()
                    && let Some((more, pending)) = thread.call(|b| b.take_glass_stats())
                {
                    redo.glass.extend(more);
                    redo.glass_pending = pending;
                }
                std::mem::take(&mut redo.glass)
            }
        }
    }

    /// A frame that measures glass is still on the GPU: its numbers come
    /// soon. [`FrameClock`] turns the loop until they are in (no frame is
    /// drawn for it unless they change the picture).
    pub fn glass_pending(&self) -> bool {
        match self {
            Renderer::Gpu { gpu, .. } => gpu.glass_stats_pending(),
            Renderer::Cpu(..) => false,
            Renderer::Threaded { redo, .. } => redo.glass_pending || !redo.glass.is_empty(),
        }
    }

    /// True once after a frame that the GPU could not show (the window
    /// system gave no image in time): draw the frame again.
    pub fn take_skipped(&mut self) -> bool {
        match self {
            Renderer::Gpu { target, .. } => target.skipped(),
            Renderer::Cpu(..) => false,
            Renderer::Threaded { redo, .. } => std::mem::take(&mut redo.skipped),
        }
    }

    /// The last frame left new pictures out (the GPU's upload budget,
    /// `BuilderOptions::upload_budget`): they come in the next frames, so
    /// draw on. [`AppWindow`] and [`FrameClock`] do.
    pub fn images_waiting(&self) -> bool {
        match self {
            Renderer::Gpu { gpu, .. } => images_waiting(gpu),
            Renderer::Cpu(..) => false,
            Renderer::Threaded { redo, .. } => redo.waiting,
        }
    }

    /// Take what the render thread finished: CPU pixels go to the window,
    /// and the window hears that a GPU frame was shown. Call it once per
    /// turn of the loop ([`FrameClock::begin`] does). The render thread
    /// wakes the loop when there is something to take. Does nothing
    /// without a render thread.
    pub fn finish(&mut self, window: &mut pf::Window) {
        let Renderer::Threaded { thread, cpu, redo } = self else { return };
        while let Some(done) = thread.poll() {
            finish_frame(done, thread.is_gpu, cpu, redo, Vec::new(), window, window.scale());
        }
    }

    /// The best renderer for the window (see [`RendererKind::order`];
    /// `RF_RENDERER` picks one). When a GPU renderer cannot start, a note
    /// goes to stderr and the next one is tried.
    pub fn new(window: &pf::Window) -> Renderer {
        let _start = rf_trace::startup::span("renderer");
        let forced = rf_util::env::parsed("RF_RENDERER", RendererKind::parse);
        let mut renderer = RendererKind::order(&window.raw_handle(), forced).iter().find_map(|kind| Renderer::try_new(*kind, window)).unwrap_or_else(|| {
            // only without the CPU renderer: it always starts
            note!("{NO_CPU_RENDERER}");
            Renderer::cpu()
        });
        renderer.set_present_mode(AppOptions::from_env().present_mode());
        renderer
    }

    /// One kind of renderer for the window. `None`: it cannot run here.
    fn try_new(kind: RendererKind, window: &pf::Window) -> Option<Renderer> {
        match kind {
            RendererKind::Cpu => rf_render::CPU_RENDERER.then(Renderer::cpu),
            // Vulkan, Metal or Direct3D 12: the one this build has.
            kind if kind == GPU_KIND => match GpuRenderer::new(&window_gpu_options()) {
                // `on_window` gives the CPU renderer when it has no surface:
                // that is "cannot run here" for this kind.
                Ok(gpu) => Some(Renderer::on_window(Box::new(gpu), window)).filter(|r| !matches!(r, Renderer::Cpu(..))),
                Err(e) => {
                    note!("{GPU_API} not available ({e}); trying the next renderer");
                    None
                }
            },
            // a GPU API that this build does not have
            RendererKind::Vulkan | RendererKind::Metal | RendererKind::D3d12 | RendererKind::WebGpu => None,
        }
    }

    /// A renderer for another window. On the GPU it shares this one's
    /// device (one GPU device for all windows, a swapchain or layer per window);
    /// otherwise it is a CPU renderer too. Declare it after its window.
    ///
    /// The renderer of a window with a render thread does not share its
    /// device: the other window gets a GPU device of its own (two threads
    /// must not use one Vulkan queue at the same time).
    pub fn for_window(&self, window: &pf::Window) -> Renderer {
        let mut renderer = match self {
            Renderer::Gpu { gpu, .. } => match gpu.share_device(&window_gpu_options()) {
                Ok(g) => Renderer::on_window(Box::new(g), window),
                Err(e) => {
                    note!("no second {GPU_API} renderer ({e}); using the CPU renderer");
                    Renderer::cpu()
                }
            },
            Renderer::Cpu(..) => Renderer::cpu(),
            Renderer::Threaded { thread, .. } if thread.is_gpu => Renderer::try_new(GPU_KIND, window).unwrap_or(Renderer::cpu()),
            Renderer::Threaded { .. } => Renderer::cpu(),
        };
        renderer.set_present_mode(AppOptions::from_env().present_mode());
        renderer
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
            target.set_present_mode(PresentMode::Immediate);
        }
        r
    }

    /// The window has a new surface (Android, after the background): the
    /// GPU renderer draws into it from now on, with the same device. The
    /// target knows the serial of the window it was made for
    /// (`RawHandle::AndroidNdk`); Android often gives the same window
    /// again, so the serial, not the address, tells. A window takes one
    /// swapchain at a time, so the old target goes before the new one is
    /// made. (A render thread, `AppOptions::render_thread`, does not follow
    /// yet.)
    #[cfg(target_os = "android")]
    fn follow_surface(&mut self, window: &pf::Window) {
        let pf::RawHandle::AndroidNdk { a_native_window, serial } = window.raw_handle() else { return };
        let Renderer::Gpu { target, .. } = self else { return };
        if a_native_window.is_null() || target.window_serial() == serial {
            return;
        }
        let Renderer::Gpu { mut gpu, target } = std::mem::replace(self, Renderer::cpu()) else { return };
        drop(target);
        match gpu.device_mut().create_android_target(a_native_window, serial) {
            Ok(target) => *self = Renderer::Gpu { gpu, target },
            Err(e) => note!("no {GPU_API} surface for the new window ({e})"),
        }
    }

    /// `gpu` drawing into `window`, or the CPU renderer when the window
    /// has nothing the GPU can draw to.
    fn on_window(mut gpu: Box<GpuRenderer>, window: &pf::Window) -> Renderer {
        let target = match window.raw_handle() {
            #[cfg(not(any(target_vendor = "apple", windows, target_arch = "wasm32")))]
            pf::RawHandle::Wayland { display, surface } => gpu.device_mut().create_wayland_target(display, surface),
            #[cfg(not(any(target_vendor = "apple", windows, target_arch = "wasm32")))]
            pf::RawHandle::Xlib { display, window } => gpu.device_mut().create_xlib_target(display, window as _),
            #[cfg(windows)]
            pf::RawHandle::Win32 { hwnd, .. } => gpu.device_mut().create_hwnd_target(hwnd),
            // SAFETY: the platform gives its live view, and windows are made
            // and drawn on the main thread.
            #[cfg(target_os = "macos")]
            pf::RawHandle::AppKit { ns_view, .. } => unsafe { gpu.device_mut().create_view_target(ns_view) },
            #[cfg(target_os = "ios")]
            pf::RawHandle::UiKit { ui_view } => unsafe { gpu.device_mut().create_view_target(ui_view) },
            #[cfg(target_os = "android")]
            pf::RawHandle::AndroidNdk { a_native_window, serial } => gpu.device_mut().create_android_target(a_native_window, serial),
            #[cfg(target_arch = "wasm32")]
            pf::RawHandle::Web => gpu.device_mut().create_canvas_target(),
            _ => return Renderer::cpu(),
        };
        match target {
            Ok(target) => Renderer::Gpu { gpu, target },
            Err(e) => {
                note!("no {GPU_API} surface ({e}); using the CPU renderer");
                Renderer::cpu()
            }
        }
    }

    /// The GPU renderer, when it runs on this thread. `None` on the CPU
    /// renderer and with a render thread: for render targets use
    /// [`Renderer::targets`], which works in every case.
    pub fn gpu(&mut self) -> Option<&mut GpuRenderer> {
        match self {
            Renderer::Gpu { gpu, .. } => Some(gpu),
            Renderer::Cpu(..) | Renderer::Threaded { .. } => None,
        }
    }

    /// The device profile of the GPU renderer and its settings
    /// (docs/device-profiles.md): the budgets it works with, and
    /// `max_frame_rate`, which [`AppWindow::open`] takes as the cap of
    /// its frame clock. `None` on the CPU renderer and with
    /// a render thread (ask before the thread starts).
    pub fn profile_settings(&self) -> Option<rf_render::gpu::ProfileSettings> {
        match self {
            Renderer::Gpu { gpu, .. } => Some(gpu.profile_settings()),
            Renderer::Cpu(..) | Renderer::Threaded { .. } => None,
        }
    }

    pub fn name(&self) -> String {
        match self {
            Renderer::Gpu { gpu, .. } => format!("{GPU_API} on {}", gpu.device_name()),
            Renderer::Cpu(..) if !rf_render::CPU_RENDERER => "none (no GPU, no CPU renderer)".into(),
            Renderer::Cpu(..) => "CPU (fatmap)".into(),
            Renderer::Threaded { thread, .. } if thread.is_threaded() => format!("{}, render thread", thread.name),
            Renderer::Threaded { thread, .. } => thread.name.clone(),
        }
    }

    /// Render `ui` at `pw x ph` physical pixels and show it in `window`,
    /// with the pictures of the UI's add-ins ([`add_in`], the developer
    /// tools) on top. For the profiler (rf-trace) this is the end of a
    /// frame. `scale`: device pixels per CSS px, the window's scale (times
    /// the zoom of the content, [`AppWindow::set_zoom`]); the UI is laid
    /// out at `pw / scale x ph / scale` CSS px.
    pub fn draw(&mut self, ui: &mut Ui, window: &mut pf::Window, pw: u32, ph: u32, scale: f32) -> Result<(), String> {
        let drawn = {
            rf_trace::zone!("app.draw");
            self.draw_frame(ui, Vec::new(), window, pw, ph, scale)
        };
        rf_trace::frame_mark();
        drawn
    }

    /// Render `ui` and show it, with the UI's add-ins' pictures and then
    /// the tools' own UIs in `overlays` on top, in order. Each tool's
    /// layout and drawing are recorded on its own lane, not as the app's
    /// work. No zone of its own and no frame mark: the caller says whose
    /// work the frame is. A loop without a [`FrameClock`] gives the
    /// add-ins their turn here.
    ///
    /// With `RF_SHOW_FPS=1` the frame rate line is drawn last, on its own
    /// lane. With a render thread the frame is handed over and this call
    /// returns before it is on the screen ([`Renderer::finish`] takes the
    /// result).
    pub fn draw_frame(&mut self, ui: &mut Ui, overlays: Vec<OverlayFrame>, window: &mut pf::Window, pw: u32, ph: u32, scale: f32) -> Result<(), String> {
        if pw == 0 || ph == 0 {
            return Ok(()); // a minimized window (`Window::physical_size`): nothing to draw
        }
        // Android: the app came back with a new window surface. Here, so
        // every app follows, whatever loop it has.
        #[cfg(target_os = "android")]
        self.follow_surface(window);
        // `RF_STARTUP_TRACE=1`: the first frame ends the start of the app
        let _start = rf_trace::startup::on().then(|| (rf_trace::startup::span("first frame"), FirstFrame));
        follow_screen(ui, window);
        let mut fps = fps::take(window.id(), ui);
        // the add-ins are out of the UI while it draws
        let mut hook = add_in::take(ui);
        let drawn = {
            let mut all = add_in::overlays(hook.as_mut(), ui, window, self);
            all.extend(overlays);
            if let Some(f) = &mut fps {
                all.push(OverlayFrame { ui: &mut f.ui, lane: f.lane.lock().unwrap_or_else(|e| e.into_inner()) });
            }
            self.draw_layers(ui, all, window, pw, ph, scale)
        };
        if let Some(hook) = hook {
            add_in::put_back(ui, hook);
        }
        if let Some(f) = fps {
            fps::put(window.id(), f);
        }
        drawn
    }

    /// [`Renderer::draw_frame`] without the frame rate line.
    fn draw_layers(&mut self, ui: &mut Ui, mut overlays: Vec<OverlayFrame>, window: &mut pf::Window, pw: u32, ph: u32, scale: f32) -> Result<(), String> {
        follow_material(ui, window);
        // CSS `env(safe-area-inset-*)` and `env(keyboard-inset-*)`: what
        // the platform reports (nothing is styled again while it stays the
        // same). The tools over the app read the same values, so a banner
        // keeps out from under a phone's status bar.
        let (seconds, curve) = window.keyboard_slide();
        // (window units in the CSS px of a zoomed UI: `scale` is the
        // window's times the zoom, `AppWindow::set_zoom`)
        let css = if scale > 0.0 { window.scale() / scale } else { 1.0 };
        let to_css = |v: [f32; 4]| if css == 1.0 { v } else { v.map(|v| v * css) };
        let env = renderfi::CssEnv { safe_area: to_css(window.safe_area()), keyboard: window.keyboard_rect().map(to_css), keyboard_slide: renderfi::KeyboardSlide { seconds, curve }, ..ui.css_env() };
        ui.set_css_env(env);
        for o in &mut overlays {
            o.ui.set_css_env(env);
        }
        // a transparent window starts from nothing, not from black
        let transparent = window.is_transparent();
        let clear = clear_color(transparent);
        ui.set_clear_color(clear);
        let (w, h) = (pw as f32 / scale, ph as f32 / scale);
        let drawn = match self {
            Renderer::Gpu { gpu, target } => {
                target.set_transparent(transparent);
                ui.set_pixel_scale(scale);
                // the UI's own targets (`Ui::render_node_to_target`)
                let jobs = ui.take_target_jobs();
                let (list, fonts) = ui.prepare_frame(w, h);
                for job in &jobs {
                    gpu.run_target_job(job, fonts).map_err(|e| e.to_string())?;
                }
                // A frame at a new size on Wayland: its commit answers the
                // configure for that size (`will_present` acks it). The
                // compositor holds a commit until the GPU has drawn its
                // buffer, and meanwhile shows the old frame in the window
                // of the new size. So the GPU finishes the frame before the
                // ack and the commit, and both apply at once (see rf-platform's
                // wayland/acks.rs). The old frame is done by then too: a new
                // swapchain waits for the GPU anyway.
                let wait = target.size() != (pw, ph) && matches!(window.raw_handle(), pf::RawHandle::Wayland { .. });
                let overlay = overlay_list(overlays, w, h, scale);
                let started = rf_util::time::Instant::now();
                // the display is told that a frame of this size comes (the
                // frame clock; on Wayland the viewport and the ack), right
                // before the swapchain commits it
                let mut told = false;
                let mut tell = |iw: u32, ih: u32| {
                    window.will_present(iw, ih);
                    told = true;
                };
                let presented = match overlay {
                    None => present_gpu(gpu, target, list, None, fonts, (pw, ph), scale, clear, wait, &mut tell),
                    Some((over, mut lane)) => present_gpu(gpu, target, list, Some((&over, &mut lane)), fonts, (pw, ph), scale, clear, wait, &mut tell),
                };
                if !told {
                    // nothing was presented (no image in time): the clock
                    // still hears of the try, as before
                    window.will_present(pw, ph);
                }
                presented?;
                if pf::log_enabled() {
                    log_present(window, started.elapsed());
                }
                if !target.skipped() {
                    // the swapchain committed a frame: popups waiting for it open
                    window.frame_presented();
                }
                wait_on_swapchain(window, render_thread::frame_waitable(target));
                Ok(())
            }
            Renderer::Cpu(cpu) => {
                check_cpu_size(pw, ph)?;
                cpu.surface_for(pw, ph);
                #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
                if let CpuTarget { surface: Some(s), damage, .. } = cpu {
                    ui.render_changes_into(s, scale, damage);
                }
                cpu.show(overlays, window, scale)
            }
            Renderer::Threaded { thread, cpu, redo } => {
                ui.set_pixel_scale(scale);
                let mut ops = thread.take_ops();
                let surface = if thread.is_gpu {
                    // the UI's own targets are drawn on the render thread too
                    ops.extend(ui.take_target_jobs().into_iter().map(target_op));
                    None
                } else {
                    // their pixels are images of the UI: they stay here
                    check_cpu_size(pw, ph)?;
                    #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
                    ui.fill_cpu_targets();
                    cpu.surface_for(pw, ph);
                    cpu.surface.take()
                };
                let (list, fonts) = ui.prepare_frame(w, h);
                let mut list = list.clone();
                let fonts = thread.fonts(fonts);
                // CPU overlays are drawn here, over the frame that comes back
                let waits = !thread.is_gpu && !overlays.is_empty();
                let mut late = Vec::new();
                if thread.is_gpu {
                    // tools over the app: their lists go after the app's
                    if let Some((over, mut lane)) = overlay_list(overlays, w, h, scale) {
                        let _lane = lane.enter();
                        list.list(std::sync::Arc::new(over), (0.0, 0.0));
                    }
                } else {
                    late = overlays;
                }
                if thread.is_gpu && std::mem::replace(&mut thread.size, (pw, ph)) != (pw, ph) {
                    // A new size. What `will_present` tells the window goes
                    // with the swapchain's next commit (Wayland: the
                    // viewport and the ack of the configure). A frame that
                    // is still on its way would commit first and take them:
                    // the old frame would be shown at the new size. So that
                    // frame is done first. (On Wayland the GPU still draws
                    // the new frame after the ack: see `Renderer::Gpu` for
                    // the way without a render thread.)
                    for done in thread.wait() {
                        finish_frame(done, true, cpu, redo, Vec::new(), window, scale);
                    }
                }
                window.will_present(pw, ph);
                thread.submit(FramePacket { ops, list, fonts, width: pw, height: ph, scale, clear, transparent, surface });
                if waits {
                    for done in thread.wait() {
                        finish_frame(done, false, cpu, redo, std::mem::take(&mut late), window, scale);
                    }
                }
                Ok(())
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

/// Prints the startup trace when the first frame is done (`rf_trace::startup`).
struct FirstFrame;

impl Drop for FirstFrame {
    fn drop(&mut self) {
        rf_trace::startup::report();
    }
}

/// A target job of the UI as a call for the render thread.
fn target_op(job: renderfi::TargetJob) -> render_thread::TargetOp {
    use render_thread::TargetOp;
    if job.destroy {
        return TargetOp::Destroy(job.name);
    }
    // (`create` is not needed apart: the render thread makes the target
    // for a list it draws; see `RenderThread::frame`)
    TargetOp::Job(job)
}

/// One display list for the tools shown over the app, in order, and the
/// lane of the first one (its GPU time is timed apart on Vulkan). Each
/// tool's layout is recorded as the tool's work. `None`: no tool.
fn overlay_list<'a>(mut overlays: Vec<OverlayFrame<'a>>, w: f32, h: f32, scale: f32) -> Option<(renderfi::DisplayList, std::sync::MutexGuard<'a, rf_trace::Lane>)> {
    if overlays.is_empty() {
        return None;
    }
    let prepare = |o: &mut OverlayFrame| {
        let _lane = o.lane.enter();
        rf_trace::zone!("tool.prepare");
        o.ui.set_pixel_scale(scale);
        o.ui.prepare_frame(w, h).0.clone()
    };
    let mut rest = overlays.split_off(1);
    let mut first = overlays.pop().expect("one overlay");
    let mut list = prepare(&mut first);
    // more tools over the app: their lists go after the first one's
    for l in rest.iter_mut().map(prepare) {
        list.list(std::sync::Arc::new(l), (0.0, 0.0));
    }
    Some((list, first.lane))
}

/// Windows: the window's frame clock waits for the swapchain's waitable
/// object (it is signaled when the display can take the next frame), so
/// the UI thread waits in its event loop and never inside a present.
fn wait_on_swapchain(window: &mut pf::Window, waitable: Option<usize>) {
    if let Some(handle) = waitable {
        window.set_frame_waitable(Some(handle as *mut std::ffi::c_void));
    }
}

/// What the render thread finished comes home (see [`Renderer::finish`]).
/// `overlays`: tools to draw over a CPU frame.
/// `RF_PLATFORM_LOG=1`: how long the GPU presents of the UI thread took,
/// once a second. A present that waits (for a free image of the
/// swapchain, `nextDrawable` on macOS) blocks the loop, and then no input
/// or display frame is handled meanwhile: many slow presents point there,
/// not at the frame clock.
fn log_present(window: &pf::Window, took: std::time::Duration) {
    use std::cell::Cell;
    use rf_util::time::Instant;
    use std::time::Duration;
    /// Since when, presents, slow ones, the longest.
    type Counts = (Option<Instant>, u32, u32, Duration);
    thread_local!(static COUNTS: Cell<Counts> = const { Cell::new((None, 0, 0, Duration::ZERO)) });
    const SLOW: Duration = Duration::from_millis(4);
    let now = Instant::now();
    COUNTS.with(|cell| {
        let (since, n, slow, longest) = cell.get();
        let since = since.unwrap_or(now);
        let (n, slow, longest) = (n + 1, slow + (took > SLOW) as u32, longest.max(took));
        let secs = now.saturating_duration_since(since).as_secs_f64();
        if secs < 1.0 {
            cell.set((Some(since), n, slow, longest));
            return;
        }
        note!(
            "[rf-app] window {}: {:.0} GPU presents/s, {slow} took longer than {} ms (the longest {:.2} ms)",
            window.id().0,
            n as f64 / secs,
            SLOW.as_millis(),
            longest.as_secs_f64() * 1e3
        );
        cell.set((None, 0, 0, Duration::ZERO));
    });
}

/// The CPU renderer draws into one surface, and a surface is at most
/// 32767 pixels wide and high (`Surface::new`). A larger window gets an
/// error for each frame, not a panic.
fn check_cpu_size(pw: u32, ph: u32) -> Result<(), String> {
    const MAX_SIDE: u32 = 32767;
    if pw > MAX_SIDE || ph > MAX_SIDE {
        return Err(format!("the window is {pw} x {ph} pixels: the CPU renderer draws at most {MAX_SIDE} x {MAX_SIDE}"));
    }
    Ok(())
}

fn finish_frame(done: render_thread::FrameDone, is_gpu: bool, cpu: &mut CpuTarget, redo: &mut Redo, overlays: Vec<OverlayFrame>, window: &mut pf::Window, scale: f32) {
    if let Some(e) = &done.error {
        note!("render failed: {e}");
    }
    redo.glass.extend(done.glass);
    redo.glass_pending = done.glass_pending;
    if is_gpu {
        wait_on_swapchain(window, done.waitable);
        redo.waiting = done.waiting;
        match done.skipped {
            true => redo.skipped = true,
            // the swapchain committed a frame: popups waiting for it open
            false => window.frame_presented_at(done.at),
        }
        return;
    }
    cpu.surface = done.surface;
    cpu.damage = done.damage;
    if let Err(e) = cpu.show(overlays, window, scale) {
        note!("render failed: {e}");
    }
}

/// Give `ui` the last reading of the device's motion sensor, for CSS
/// `env(device-tilt-x)` and `env(device-tilt-y)` (`None` while the sensor
/// does not run: the fallback). The UI smooths it and styles again only
/// the nodes that read it, at most 30 times a second; the same reading
/// again costs nothing. [`AppWindow::draw`] calls it before each update,
/// and after it starts the sensor while the UI reads the tilt
/// (`Platform::want_device_tilt`, `Ui::device_tilt_wanted`).
pub fn follow_tilt(ui: &mut Ui, platform: &pf::Platform) {
    let tilt = platform.device_tilt();
    if tilt != ui.css_env().device_tilt {
        ui.set_device_tilt(tilt);
    }
}

/// Give `ui` what the renderer found behind its glass (the luminance and
/// the contrast of the backdrop, `Renderer::take_glass_stats`): the shadow
/// of a glass follows it, and a small glass with `glass-tint: auto` turns
/// light or dark (`:glass-dark`). [`AppWindow::draw`] calls it before each
/// update; a loop of its own calls it there too.
pub fn follow_glass(ui: &mut Ui, renderer: &mut Renderer) {
    let stats = renderer.take_glass_stats();
    if !stats.is_empty() {
        ui.set_glass_stats(&stats);
    }
}

/// Tell `ui` about the screen `window` is on: the layout of its color
/// stripes, for LCD text. Each window has its own UI, and each can be on
/// another screen (or move to one), so this is done per window before every
/// frame. A changed layout makes the UI want a new frame.
pub fn follow_screen(ui: &mut Ui, window: &pf::Window) {
    ui.set_subpixel_order(subpixel_order(window.subpixel()));
}

/// The profiler's viewer over the app: its list and the lane its work is
/// recorded on.
type ToolOverlay<'a> = (&'a renderfi::DisplayList, &'a mut rf_trace::Lane);

/// Present the frame's list on the window's swapchain, with the
/// profiler's viewer on top when it is open. `size` is the window size in
/// device pixels. `before(width, height)` runs right before the frame goes
/// to the window system, with the size of the window image (see
/// `pf::Window::will_present`); `wait`: the GPU finishes the frame first.
///
/// The viewer's list is drawn after the app's, and timed on the lane "GPU
/// tools" where the backend has GPU times, so it does not count as the
/// app's GPU time.
#[allow(clippy::too_many_arguments)]
fn present_gpu(gpu: &mut GpuRenderer, target: &mut GpuTarget, list: &renderfi::DisplayList, overlay: Option<ToolOverlay>, fonts: &renderfi::FontCollection, size: (u32, u32), scale: f32, clear: u32, wait: bool, before: &mut dyn FnMut(u32, u32)) -> Result<(), String> {
    let overlay = overlay.map(|(list, lane)| rf_render::Overlay { list, lane });
    let mut hook = rf_render::gpu::PresentHook { wait, before: Some(before) };
    gpu.present_frame(target, list, overlay, fonts, size, scale, clear, &mut hook).map_err(|e| e.to_string())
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
/// macOS and iOS the Command key does that job, so there Command also counts as
/// Ctrl for the UI (see `pf::Modifiers::command`).
pub fn map_mods(m: pf::Modifiers) -> Modifiers {
    Modifiers { shift: m.shift, ctrl: m.ctrl || (cfg!(target_vendor = "apple") && m.logo), alt: m.alt, logo: m.logo }
}

pub fn map_button(b: pf::MouseButton) -> PointerButton {
    match b {
        pf::MouseButton::Left => PointerButton::Primary,
        pf::MouseButton::Right => PointerButton::Secondary,
        pf::MouseButton::Middle => PointerButton::Middle,
        pf::MouseButton::Other(n) => PointerButton::Other(n),
    }
}

/// The time new pictures may take in one frame of a window
/// (`BuilderOptions::upload_budget`): many pictures that arrive at once
/// (a grid of photos that scrolls) are spread over a few frames, and no
/// frame waits for all of them.
pub const IMAGE_UPLOAD_BUDGET: std::time::Duration = std::time::Duration::from_millis(2);

/// The options of a GPU renderer that draws a window: the defaults, with
/// the [`IMAGE_UPLOAD_BUDGET`].
fn window_gpu_options() -> GpuOptions {
    let mut options = GpuOptions::default();
    options.builder.upload_budget = Some(IMAGE_UPLOAD_BUDGET);
    options
}

/// The GPU renderer's last frame left new pictures out (over its upload
/// budget).
pub(crate) fn images_waiting(gpu: &GpuRenderer) -> bool {
    gpu.build_stats().images_waiting > 0
}

/// What made a wheel event, for the scroll physics.
pub fn map_wheel_source(s: pf::WheelSource) -> ScrollSource {
    match s {
        pf::WheelSource::Unknown => ScrollSource::Unknown,
        pf::WheelSource::Wheel => ScrollSource::Wheel,
        pf::WheelSource::Touchpad => ScrollSource::Touchpad,
    }
}

/// The pointing devices of the platform, as `@media` asks.
pub fn map_pointer_devices(p: pf::PointerDevices) -> renderfi::PointerDevices {
    let accuracy = |a: pf::PointerAccuracy| match a {
        pf::PointerAccuracy::None => renderfi::Pointer::None,
        pf::PointerAccuracy::Coarse => renderfi::Pointer::Coarse,
        pf::PointerAccuracy::Fine => renderfi::Pointer::Fine,
    };
    renderfi::PointerDevices { pointer: accuracy(p.pointer), hover: p.hover, any_fine: p.any_fine, any_coarse: p.any_coarse, any_hover: p.any_hover }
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
        // the number pad types the same characters as the main block
        pf::Key::Char(c) | pf::Key::Numpad(c) => Key::Char(*c),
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
        pf::Key::Insert => Key::Insert,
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
        pf::Event::Pointer { x, y, phase, kind, id, button, mods, .. } => Input::Pointer(PointerEvent {
            phase: match phase {
                pf::PointerPhase::Moved => PointerPhase::Move,
                pf::PointerPhase::Down => PointerPhase::Down,
                pf::PointerPhase::Up => PointerPhase::Up,
                pf::PointerPhase::Cancelled => PointerPhase::Cancel,
                pf::PointerPhase::Left => PointerPhase::Leave,
            },
            x: *x,
            y: *y,
            button: map_button(*button),
            mods: map_mods(*mods),
            kind: match kind {
                pf::PointerKind::Pen => PointerKind::Pen,
                pf::PointerKind::Touch => PointerKind::Touch,
            },
            id: *id,
        }),
        pf::Event::Wheel { dx, dy, source, .. } => Input::Scroll { dx: *dx, dy: *dy, source: map_wheel_source(*source) },
        pf::Event::ScrollPhase { phase, momentum, .. } => Input::ScrollPhase(map_scroll_phase(*phase, *momentum)?),
        pf::Event::Key { key, pressed, mods, .. } => Input::Key { key: map_key(key)?, pressed: *pressed, mods: map_mods(*mods) },
        pf::Event::Text { text, .. } => Input::Text(text.clone()),
        pf::Event::ImePreedit { text, .. } => Input::ImePreedit(text.clone()),
        pf::Event::ImeFinish { .. } => Input::ImeFinish,
        // the system filled a field in, or the user typed in the system's
        // own field for it (Window::set_autofill)
        pf::Event::Autofill { field, text, selection, .. } => Input::Autofill { node: renderfi::NodeId(*field), text: text.clone(), selection: *selection },
        pf::Event::DragEnter { x, y, mimes, .. } => Input::DropEnter { x: *x, y: *y, mimes: mimes.clone() },
        pf::Event::DragMove { x, y, .. } => Input::DropMove { x: *x, y: *y },
        pf::Event::DragLeave { .. } | pf::Event::Drop { data: None, .. } => Input::DropLeave,
        pf::Event::Drop { x, y, data: Some(item), .. } => Input::Drop { x: *x, y: *y, mime: item.mime.clone(), data: item.bytes.clone() },
        pf::Event::Pinch { x, y, delta, phase, .. } => Input::Pinch {
            x: *x,
            y: *y,
            scale: 1.0 + *delta,
            rotation: 0.0,
            phase: match phase {
                pf::GesturePhase::Began => PinchPhase::Begin,
                pf::GesturePhase::Changed => PinchPhase::Change,
                pf::GesturePhase::Ended | pf::GesturePhase::Cancelled => PinchPhase::End,
            },
        },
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

/// When a drag inside the app (a `draggable` node with `drag-data`) is
/// at (x, y) outside the window: hand it to the system as a drag of its
/// data ([`start_drag_out`]), so the app's other windows (and other apps)
/// take it as a drop from outside: the same `on-drop` targets with
/// `drop-accept` get it. The UI's drag ends with "drag-cancel"; the end
/// comes as `Event::DragEnded` (after a `Move`, delete the data). Does
/// nothing otherwise. `AppWindow::event` does the same for every pointer
/// move, with the cancel on the app's input path ([`start_drag_out_of_window`]).
pub fn drag_out_of_window(ui: &mut Ui, window: &mut pf::Window, x: f32, y: f32) -> Vec<Action> {
    if start_drag_out_of_window(ui, window, x, y) { ui.input(Input::PointerCancel) } else { Vec::new() }
}

/// The first half of [`drag_out_of_window`]: starts the system's drag
/// when the UI's drag is at (x, y) outside the window. True when it did:
/// then give the UI `Input::PointerCancel` (on the app's input path, as
/// `AppWindow::event` does), which ends the UI's drag.
pub fn start_drag_out_of_window(ui: &Ui, window: &mut pf::Window, x: f32, y: f32) -> bool {
    let Some((mime, data)) = ui.drag_payload() else { return false };
    if !outside(window, x, y) {
        return false;
    }
    let mut out = pf::MimeData::new().with(mime, data.as_bytes().to_vec());
    if !mime.starts_with("text/") {
        // a plain text copy, for apps that take only text
        out = out.with_text(data);
    }
    window.start_drag(out, &[pf::DragAction::Move, pf::DragAction::Copy], None);
    true
}

/// An image file in memory of premultiplied 0xAARRGGBB pixels (`width *
/// height`, rows top to bottom), in `format` (`Auto`: PNG), for example for
/// `MimeData::with_png`. Decode files with `renderfi::rf_image::decode`.
pub fn encode_image(pixels: &[u32], width: u32, height: u32, format: renderfi::rf_image::ImageFormat) -> std::io::Result<Vec<u8>> {
    use renderfi::rf_image::{EncodeOptions, ImageBuf, Registry};
    let n = width as usize * height as usize;
    if pixels.len() < n {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "encode_image: the pixels do not fill the size"));
    }
    let image = ImageBuf::new(width, height, pixels[..n].to_vec())?;
    let mut out = Vec::new();
    Registry::standard().encoder_for(format, None)?.encode(&image, &EncodeOptions::default(), &mut out)?;
    Ok(out)
}

/// The `cursor` CSS value under the pointer as a platform cursor.
pub fn cursor_icon(ui: &Ui) -> pf::CursorIcon {
    let name = ui.context().atom_name(ui.cursor()).unwrap_or_default();
    cursor_for(&name)
}

/// The platform cursor for a CSS `cursor` keyword. A keyword the
/// platforms have no cursor for gets the nearest one.
pub fn cursor_for(name: &str) -> pf::CursorIcon {
    match name {
        "pointer" | "alias" | "copy" | "context-menu" | "help" => pf::CursorIcon::Pointer,
        "text" | "vertical-text" => pf::CursorIcon::Text,
        "move" | "all-scroll" => pf::CursorIcon::Move,
        "ew-resize" | "col-resize" | "e-resize" | "w-resize" => pf::CursorIcon::ResizeHorizontal,
        "ns-resize" | "row-resize" | "n-resize" | "s-resize" => pf::CursorIcon::ResizeVertical,
        "nwse-resize" | "nw-resize" | "se-resize" => pf::CursorIcon::ResizeNwse,
        "nesw-resize" | "ne-resize" | "sw-resize" => pf::CursorIcon::ResizeNesw,
        "grab" => pf::CursorIcon::Grab,
        "grabbing" => pf::CursorIcon::Grabbing,
        "not-allowed" | "no-drop" => pf::CursorIcon::NotAllowed,
        "crosshair" | "cell" => pf::CursorIcon::Crosshair,
        // auto, default, none, progress, wait, zoom-in, zoom-out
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
    // a signal written from another thread (SignalSender) wakes the loop too
    let waker = platform.waker();
    ui.set_signal_waker(move || waker.wake());
}

/// `RF_AUTOCLOSE_MS`: close the app after this long (for checking a
/// window without a person). `None` when unset.
pub fn auto_close() -> Option<std::time::Duration> {
    rf_util::env::number::<u64>("RF_AUTOCLOSE_MS").map(std::time::Duration::from_millis)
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

/// Give the UI the system's languages and regional format
/// ([`pf::Platform::system_locales`], or [`pf::system_locales`] without a
/// platform): the UI shows the language table that matches best and
/// formats numbers and dates in the regional format, unless the app chose
/// ([`Ui::set_locale`]). `AppWindow` does it when it opens and when the
/// user changes the setting. Gives the serial it read.
pub fn apply_locales(ui: &mut Ui, platform: Option<&pf::Platform>) -> u64 {
    let (serial, l) = match platform {
        Some(p) => (p.locales_serial(), p.system_locales()),
        None => (pf::locales_serial(), pf::system_locales()),
    };
    ui.set_system_locales(&l.languages, &l.format);
    serial
}

/// `Bridge::update` for an app with one window, plus the window's place
/// on the screen (X11), so screen readers get screen coordinates. Call it
/// after each turn of the loop; it costs nothing while no screen reader
/// runs.
/// Give the UI the system's look: reduced motion, the scroll bar setting,
/// dark mode (`@media (prefers-color-scheme: dark)`), high contrast
/// (`@media (prefers-contrast: more)`) and less transparency (`@media
/// (prefers-reduced-transparency: reduce)`), the pointing devices (`@media
/// (pointer)`, `(hover)`, `(any-pointer)`, `(any-hover)`), and the accent color
/// for the platform skins (`Ui::set_system_accent`). `AppWindow`
/// does it when it opens; call it again when `Platform::appearance`
/// changes.
pub fn apply_appearance(ui: &mut Ui, look: &pf::Appearance) {
    ui.set_reduced_motion(look.reduced_motion);
    ui.set_jump_to_click(look.scroll_jump);
    // `RF_SMOOTH_WHEEL=0`: wheel notches jump instead of gliding
    if rf_util::env::flag("RF_SMOOTH_WHEEL") == Some(false) {
        ui.set_scroll_config(renderfi::ScrollConfig { smooth_wheel: false, ..ui.scroll_config() });
    }
    ui.set_system_color_scheme(if look.dark { renderfi::ColorScheme::Dark } else { renderfi::ColorScheme::Light });
    ui.set_contrast(if look.high_contrast { renderfi::Contrast::More } else { renderfi::Contrast::NoPreference });
    ui.set_reduced_transparency(look.reduced_transparency);
    // the pointing devices: `@media (pointer)`, `(hover)`, `(any-pointer)`, `(any-hover)`
    ui.set_pointer_devices(map_pointer_devices(look.pointer));
    // the platform skins take their accent color from the system
    ui.set_system_accent(look.accent);
}

pub fn update_access(access: &mut rf_access::Bridge, window: &pf::Window, ui: &Ui, drew: bool) {
    rf_trace::zone!("app.access");
    access.set_native(native_window(window));
    if access.is_active() {
        access.set_geometry(window.screen_position(), window.scale());
        access.update(ui, drew);
    }
}

/// The OS window behind `window` for the screen reader bridge: UIA and
/// NSAccessibility answer through it (see `rf_access::Native`).
pub fn native_window(window: &pf::Window) -> rf_access::Native {
    match window.raw_handle() {
        pf::RawHandle::Win32 { hwnd, .. } => rf_access::Native::Win32 { hwnd: hwnd as usize },
        pf::RawHandle::AppKit { ns_view, ns_window } => rf_access::Native::AppKit { view: ns_view as usize, window: ns_window as usize },
        pf::RawHandle::Web => rf_access::Native::Web,
        _ => rf_access::Native::None,
    }
}

/// True when the window system has a primary selection (X11, Wayland;
/// the headless backend has one for tests).
pub fn has_primary_selection(platform: &pf::Platform) -> bool {
    matches!(platform.backend(), pf::Backend::Wayland | pf::Backend::X11 | pf::Backend::Headless)
}

/// True when a key press is an edit command of the UI's key table (copy,
/// paste, undo...) that the focused text field or native widget takes:
/// do not use it as an app shortcut then.
pub fn is_edit_key(ui: &Ui, event: &pf::Event) -> bool {
    let pf::Event::Key { key, pressed: true, mods, .. } = event else { return false };
    let Some(key) = map_key(key) else { return false };
    (ui.takes_text() || ui.focused().is_some_and(|f| ui.is_editable(f))) && ui.edit_command_of(&key, map_mods(*mods)).is_some()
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

#[cfg(feature = "tools")]
/// The profiler's Save, Load and Export JSON through the desktop's file
/// dialogs (rf-services) instead of the path field. Once per loop turn call
/// [`ProfilerFiles::ask`]; give each event of `Services::take_events` to
/// [`ProfilerFiles::answer`] first.
pub struct ProfilerFiles {
    parent: rf_services::ParentWindow,
    /// The open dialog and what its file is for.
    asked: Option<(rf_services::RequestId, rf_profiler::FileAction)>,
}

#[cfg(feature = "tools")]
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

    /// A pretend system changes its languages while the app runs: the UI
    /// follows, until the app chooses; the headless system has none at first.
    #[test]
    fn the_ui_follows_the_system_locales() {
        let mut p = pf::Platform::headless();
        let mut ui = Ui::with_threads(1);
        ui.set_language_text("en", "hi = Hello");
        ui.set_language_text("de", "hi = Hallo");
        ui.set_locale(&renderfi::LocaleInfo { language: renderfi::LocaleChoice::System, ..Default::default() }).unwrap();
        let first = apply_locales(&mut ui, Some(&p));
        assert_eq!(ui.system_locales(), Vec::<String>::new());
        p.inject_locales(Some(pf::SystemLocales { languages: vec!["de-AT".into(), "en".into()], format: "de-AT".into() }));
        assert_ne!(p.locales_serial(), first, "a change counts the serial up");
        apply_locales(&mut ui, Some(&p));
        assert_eq!(ui.language(), Some("de"));
        assert_eq!(ui.format_locale(), "de-AT");
        p.inject_locales(Some(pf::SystemLocales { languages: vec!["en-GB".into()], format: "en-GB".into() }));
        apply_locales(&mut ui, Some(&p));
        assert_eq!(ui.language(), Some("en"));
        ui.use_language("de").unwrap();
        p.inject_locales(Some(pf::SystemLocales { languages: vec!["en-US".into()], format: "en-US".into() }));
        apply_locales(&mut ui, Some(&p));
        assert_eq!(ui.language(), Some("de"), "the app chose");
        assert_eq!(ui.format_locale(), "en-US");
        p.inject_locales(None);
    }

    #[test]
    fn number_pad_keys_are_characters() {
        assert_eq!(map_key(&pf::Key::Numpad('7')), Some(Key::Char('7')));
        assert_eq!(map_key(&pf::Key::Numpad('.')), Some(Key::Char('.')));
        assert_eq!(map_key(&pf::Key::Char('7')), Some(Key::Char('7')));
    }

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
        let png = encode_image(&pixels, 3, 2, renderfi::rf_image::ImageFormat::Png).unwrap();
        assert_eq!(&png[1..4], b"PNG");
        let img = renderfi::rf_image::decode(&png).unwrap();
        assert_eq!((img.width(), img.height()), (3, 2));
        assert_eq!(img.pixels(), pixels);
        assert!(encode_image(&pixels, 4, 2, renderfi::rf_image::ImageFormat::Png).is_err());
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
    fn the_chosen_color_scheme_goes_to_the_platform() {
        use renderfi::ColorScheme;
        let mut platform = pf::Platform::headless();
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(r#"<box style="width: 100; height: 100"/>"#).unwrap();
        ui.set_root(root).unwrap();
        let desc = pf::WindowDesc { width: 100, height: 100, ..Default::default() };
        let mut w = AppWindow::open(&mut platform, &desc, ui, None).unwrap();
        platform.wait_events(Some(std::time::Duration::ZERO));
        w.draw();
        assert_eq!(platform.preferred_dark_calls(), vec![], "the system's scheme: nothing to tell");
        w.ui.set_preferred_color_scheme(Some(ColorScheme::Dark));
        w.draw();
        w.draw();
        assert_eq!(platform.preferred_dark_calls(), vec![Some(true)], "once, when it changes");
        w.ui.set_preferred_color_scheme(Some(ColorScheme::Light));
        w.draw();
        w.ui.set_preferred_color_scheme(None);
        w.draw();
        assert_eq!(platform.preferred_dark_calls(), vec![Some(true), Some(false), None]);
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
        if rf_util::env::is_set("RF_SUBPIXEL") {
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
