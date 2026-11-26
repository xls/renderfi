//! rf-app: the small glue every renderfi app with a native window needs.
//!
//! - [`Renderer`]: Vulkan when available, else the CPU reference renderer
//!   (fatmap). `RF_RENDERER=cpu` forces the CPU path.
//! - [`map_mods`], [`map_key`], [`map_button`]: rf-platform input to
//!   renderfi input.
//! - [`map_event`]: a whole window event as renderfi input, for apps that
//!   have nothing to do between the two (drags from other apps included).
//! - [`answer_drag`]: tell the window whether the UI takes a drag (after
//!   the UI saw the event), [`start_drag_out`]: turn a UI drag into a drag
//!   to other apps.
//! - [`Renderer::for_window`]: another window's renderer on the same GPU.
//! - [`encode_png`]: pixels to a PNG file in memory (to copy images).
//! - [`cursor_icon`]: the CSS `cursor` under the pointer as a platform cursor.
//! - [`auto_close`]: `RF_AUTOCLOSE_MS`, for checking an app without a person.
//!
//! renderfi itself has no OS code; this crate is where the two meet.

use renderfi::{Action, Input, Key, Modifiers, PointerButton, Surface, Ui};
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
        Renderer::on_window(Box::new(gpu), window)
    }

    /// A renderer for another window. With Vulkan it shares this one's
    /// device (one GPU device for all windows, a swapchain per window);
    /// otherwise it is a CPU renderer too. Declare it after its window.
    pub fn for_window(&self, window: &pf::Window) -> Renderer {
        match self {
            Renderer::Gpu { gpu, .. } => match gpu.share_device(&VulkanOptions::default()) {
                Ok(g) => Renderer::on_window(Box::new(g), window),
                Err(e) => {
                    eprintln!("no second Vulkan renderer ({e}); using the CPU renderer");
                    Renderer::Cpu { surface: None }
                }
            },
            Renderer::Cpu { .. } => Renderer::Cpu { surface: None },
        }
    }

    /// `gpu` drawing into `window`, or the CPU renderer when the window
    /// has no Vulkan surface.
    fn on_window(mut gpu: Box<VulkanRenderer>, window: &pf::Window) -> Renderer {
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
/// top to bottom), for `MimeData::with_png`. It is written by fatmap's PNG
/// writer through a file in the temp directory. Decode PNGs with
/// `renderfi::rf_image::decode`.
pub fn encode_png(pixels: &[u32], width: u32, height: u32) -> std::io::Result<Vec<u8>> {
    use std::sync::atomic::{AtomicU32, Ordering};
    if width == 0 || height == 0 || pixels.len() < width as usize * height as usize {
        return Err(std::io::Error::other("encode_png: the pixels do not fill the size"));
    }
    let mut s = Surface::new(width, height);
    let (dst, stride) = s.pixels_mut();
    for (row, src) in pixels.chunks_exact(width as usize).take(height as usize).enumerate() {
        dst[row * stride as usize..][..width as usize].copy_from_slice(src);
    }
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let path = std::env::temp_dir().join(format!("rf-png-{}-{}.png", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let result = s.write_png(&path).and_then(|_| std::fs::read(&path));
    let _ = std::fs::remove_file(&path);
    result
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

/// `RF_AUTOCLOSE_MS`: close the app after this long (for checking a
/// window without a person). `None` when unset.
pub fn auto_close() -> Option<std::time::Duration> {
    std::env::var("RF_AUTOCLOSE_MS").ok().and_then(|v| v.parse::<u64>().ok()).map(std::time::Duration::from_millis)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
