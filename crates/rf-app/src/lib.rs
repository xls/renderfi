//! rf-app: the small glue every renderfi app with a native window needs.
//!
//! - [`Renderer`]: Vulkan when available, else the CPU reference renderer
//!   (fatmap). `RF_RENDERER=cpu` forces the CPU path.
//! - [`map_mods`], [`map_key`], [`map_button`]: rf-platform input to
//!   renderfi input.
//! - [`map_event`]: a whole window event as renderfi input, for apps that
//!   have nothing to do between the two.
//! - [`cursor_icon`]: the CSS `cursor` under the pointer as a platform cursor.
//! - [`auto_close`]: `RF_AUTOCLOSE_MS`, for checking an app without a person.
//! - [`use_assets`]: the app's asset files (a bundle, or `RF_ASSETS_DIR` with
//!   hot reload), with loads and file changes waking the event loop.
//!
//! renderfi itself has no OS code; this crate is where the two meet.

use renderfi::{Input, Key, Modifiers, PointerButton, Surface, Ui};
use rf_platform as pf;
use rf_vulkan::{SwapchainTarget, VulkanOptions, VulkanRenderer};

/// The GPU renderer, or the CPU one as a fallback.
pub enum Renderer {
    Gpu { gpu: Box<VulkanRenderer>, target: SwapchainTarget },
    Cpu { surface: Option<Surface> },
}

impl Renderer {
    /// Vulkan on the window's surface, else the CPU renderer (with a note on stderr).
    pub fn new(window: &pf::Window) -> Renderer {
        if std::env::var("RF_RENDERER").as_deref() == Ok("cpu") {
            return Renderer::Cpu { surface: None };
        }
        let gpu = match VulkanRenderer::new(&VulkanOptions::default()) {
            Ok(g) => g,
            Err(e) => {
                eprintln!("Vulkan not available ({e}); using the CPU renderer");
                return Renderer::Cpu { surface: None };
            }
        };
        let mut gpu = Box::new(gpu);
        let target = match window.raw_handle() {
            pf::RawHandle::Wayland { display, surface } => gpu.create_wayland_target(display, surface),
            pf::RawHandle::Xlib { display, window } => gpu.create_xlib_target(display, window as _),
            pf::RawHandle::Headless => return Renderer::Cpu { surface: None },
        };
        match target {
            Ok(target) => Renderer::Gpu { gpu, target },
            Err(e) => {
                eprintln!("no Vulkan surface ({e}); using the CPU renderer");
                Renderer::Cpu { surface: None }
            }
        }
    }

    /// The GPU renderer, when Vulkan runs (for render targets: 3D views,
    /// custom renderers).
    pub fn gpu(&mut self) -> Option<&mut VulkanRenderer> {
        match self {
            Renderer::Gpu { gpu, .. } => Some(gpu),
            Renderer::Cpu { .. } => None,
        }
    }

    pub fn name(&self) -> String {
        match self {
            Renderer::Gpu { gpu, .. } => format!("Vulkan on {}", gpu.device_name()),
            Renderer::Cpu { .. } => "CPU (fatmap)".into(),
        }
    }

    /// Render `ui` at `pw x ph` physical pixels and show it in `window`.
    pub fn draw(&mut self, ui: &mut Ui, window: &mut pf::Window, pw: u32, ph: u32, scale: f32) -> Result<(), String> {
        // the screen's color stripes, for LCD text (they can change with the screen)
        ui.set_subpixel_order(subpixel_order(window.subpixel()));
        match self {
            Renderer::Gpu { gpu, target } => {
                ui.set_pixel_scale(scale);
                let (list, fonts) = ui.prepare_frame(pw as f32 / scale, ph as f32 / scale);
                gpu.present(target, list, fonts, pw, ph, scale, 0xFF00_0000).map_err(|e| e.to_string())
            }
            Renderer::Cpu { surface } => {
                if surface.as_ref().is_none_or(|s| s.width() != pw || s.height() != ph) {
                    *surface = Some(Surface::new(pw.max(1), ph.max(1)));
                }
                let s = surface.as_mut().unwrap();
                ui.render_into(s, scale);
                let (pixels, stride) = s.pixels();
                window.present(pixels, pw, ph, stride).map_err(|e| e.to_string())
            }
        }
    }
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

pub fn map_mods(m: pf::Modifiers) -> Modifiers {
    Modifiers { shift: m.shift, ctrl: m.ctrl, alt: m.alt, logo: m.logo }
}

pub fn map_button(b: pf::MouseButton) -> PointerButton {
    match b {
        pf::MouseButton::Left => PointerButton::Primary,
        pf::MouseButton::Right => PointerButton::Secondary,
        pf::MouseButton::Middle => PointerButton::Middle,
        pf::MouseButton::Other(n) => PointerButton::Other(n),
    }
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
        pf::Event::Wheel { dx, dy, .. } => Input::Wheel { dx: *dx, dy: *dy },
        pf::Event::Key { key, pressed, mods, .. } => Input::Key { key: map_key(key)?, pressed: *pressed, mods: map_mods(*mods) },
        pf::Event::Text { text, .. } => Input::Text(text.clone()),
        pf::Event::ImePreedit { text, .. } => Input::ImePreedit(text.clone()),
        _ => return None,
    })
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
