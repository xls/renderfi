//! rf-platform: native windows, input and presentation, without crates.
//!
//! Optional: the renderfi core also runs embedded (the host passes surfaces and
//! input events). This crate is the standalone path for desktop apps.
//!
//! Backends: Linux Wayland (primary), Linux X11 (fallback; selected when
//! WAYLAND_DISPLAY is unset or RF_PLATFORM=x11), Windows (Win32), headless
//! (tests). macOS, iOS and Android come later behind the same API.
//!
//! Presentation for now is CPU pixels (fatmap renders into a buffer, the
//! window shows it). GPU surfaces (Vulkan/Metal) will be exposed through
//! [`Window::raw_handle`].
//!
//! # Layout of this crate
//!
//! The public API in this file is the same on every OS. All OS code lives in
//! `src/backend/`, one module per backend. Each backend implements two private
//! traits (`BackendImpl` and `WindowImpl`). See `backend/mod.rs` for how to
//! add a new OS.
//!
//! # Environment variables
//!
//! - `RF_PLATFORM`: `wayland`, `x11`, `windows` or `headless`. Forces a
//!   backend.
//! - `RF_SCALE`: scale factor for X11 (overrides `Xft.dpi`).
//! - `RF_SUBPIXEL`: `rgb`, `bgr`, `vrgb`, `vbgr` or `none`. The layout of the
//!   screen's color stripes, when the window system does not know it or is
//!   wrong (see [`Window::subpixel`]).
//!
//! # Clipboard and input methods
//!
//! [`Window::set_clipboard`] copies text, [`Window::request_clipboard`]
//! pastes: the text arrives later as [`Event::Clipboard`], because on
//! Wayland and X11 another app has to send it. Waiting never blocks the
//! event loop.
//!
//! Input methods (for Chinese, Japanese, Korean and more) are off until a
//! text field has focus: call [`Window::set_ime_allowed`] then, and
//! [`Window::set_ime_cursor_area`] whenever the caret moves, so the
//! candidate list appears next to it. The input method then sends
//! [`Event::ImePreedit`] (text being composed) and [`Event::Text`]
//! (committed text).
//!
//! - `RF_PLATFORM_LOG=1`: print backend activity (configure, present, frame
//!   callbacks) to stderr.

use std::fmt;
use std::sync::Arc;

mod appearance;
mod backend;
mod keysym;
mod utf16;
mod vkey;

pub use appearance::{Appearance, ColorScheme};

use backend::{BackendImpl, WakeImpl, WindowImpl};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowId(pub u64);

#[derive(Clone, Debug)]
pub struct WindowDesc {
    pub title: String,
    /// Logical size.
    pub width: u32,
    pub height: u32,
    pub resizable: bool,
    /// Wayland app_id / X11 WM_CLASS.
    pub app_id: String,
}

impl Default for WindowDesc {
    fn default() -> Self {
        WindowDesc { title: "renderfi".into(), width: 1280, height: 800, resizable: true, app_id: "renderfi".into() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Other(u16),
}

/// Modifier keys held during an event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Super / Command / Windows key.
    pub logo: bool,
}

/// Layout-independent named keys plus characters for everything else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// The key's character on the current layout (lowercase for letters).
    Char(char),
    Enter,
    Tab,
    Backspace,
    Delete,
    Escape,
    Space,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    F(u8),
    Shift,
    Control,
    Alt,
    Logo,
    Unknown(u32),
}

/// How the color stripes of the screen's pixels are laid out. Text can be
/// drawn sharper when this is known (LCD or subpixel text).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Subpixel {
    /// The window system does not say.
    #[default]
    Unknown,
    /// No stripes (OLED, e-paper, a projector).
    None,
    /// Red, green, blue from left to right.
    Rgb,
    /// Blue, green, red from left to right.
    Bgr,
    /// Red, green, blue from top to bottom.
    VerticalRgb,
    /// Blue, green, red from top to bottom.
    VerticalBgr,
}

impl Subpixel {
    /// The layout when the panel is turned clockwise by this many quarter
    /// turns (a monitor in portrait mode). One turn brings the left edge
    /// to the top: RGB from left to right becomes RGB from top to bottom.
    #[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
    pub(crate) fn rotated(self, quarter_turns: u32) -> Subpixel {
        const CYCLE: [Subpixel; 4] = [Subpixel::Rgb, Subpixel::VerticalRgb, Subpixel::Bgr, Subpixel::VerticalBgr];
        match CYCLE.iter().position(|s| *s == self) {
            Some(i) => CYCLE[(i + quarter_turns as usize) % 4],
            None => self, // unknown or no stripes: turning changes nothing
        }
    }

    /// From a name: the values of `Xft.rgba` and of `RF_SUBPIXEL`.
    pub fn parse(name: &str) -> Option<Subpixel> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "unknown" => Subpixel::Unknown,
            "none" => Subpixel::None,
            "rgb" => Subpixel::Rgb,
            "bgr" => Subpixel::Bgr,
            "vrgb" => Subpixel::VerticalRgb,
            "vbgr" => Subpixel::VerticalBgr,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorIcon {
    Default,
    Pointer,
    Text,
    Move,
    ResizeHorizontal,
    ResizeVertical,
    ResizeNwse,
    ResizeNesw,
    Grab,
    Grabbing,
    NotAllowed,
    Crosshair,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The window's size or scale changed. `width`/`height` are logical;
    /// the buffer to present is `ceil(width * scale) x ceil(height * scale)`.
    Resized { window: WindowId, width: u32, height: u32, scale: f32 },
    CloseRequested { window: WindowId },
    /// The window needs a new frame (exposed, or `request_redraw` was called).
    RedrawRequested { window: WindowId },
    Focused { window: WindowId, focused: bool },
    /// Logical coordinates relative to the window's top-left.
    PointerMoved { window: WindowId, x: f32, y: f32 },
    PointerLeft { window: WindowId },
    PointerButton { window: WindowId, x: f32, y: f32, button: MouseButton, pressed: bool, mods: Modifiers },
    /// Logical pixels; positive y scrolls content down (wheel towards the user).
    Wheel { window: WindowId, dx: f32, dy: f32, mods: Modifiers },
    Key { window: WindowId, key: Key, pressed: bool, repeat: bool, mods: Modifiers },
    /// Committed text (typed characters, compose results, IME commits).
    Text { window: WindowId, text: String },
    /// The input method's not yet committed text (pre-edit). Show it at
    /// the caret. Each event replaces the one before; empty `text` means
    /// the pre-edit is gone. `cursor` is a byte range in `text` (start, end)
    /// to show as caret or selection, `None` to show none. When the input
    /// method commits, `ImePreedit` with empty text comes first, then
    /// `Text`. Only sent while [`Window::set_ime_allowed`] is on.
    ImePreedit { window: WindowId, text: String, cursor: Option<(usize, usize)> },
    /// The answer to [`Window::request_clipboard`]. `None` when the
    /// clipboard is empty, holds no text, or the other app did not answer.
    Clipboard { window: WindowId, text: Option<String> },
}

/// What a window asked of the input method. See [`Window::ime_state`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImeState {
    /// Set by [`Window::set_ime_allowed`].
    pub allowed: bool,
    /// Set by [`Window::set_ime_cursor_area`]: x, y, width, height.
    pub cursor_area: Option<(f32, f32, f32, f32)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

/// Native handles for GPU backends (later milestones).
#[derive(Clone, Copy, Debug)]
pub enum RawHandle {
    Wayland { display: *mut std::ffi::c_void, surface: *mut std::ffi::c_void },
    Xlib { display: *mut std::ffi::c_void, window: u64 },
    /// Windows: the window (`HWND`) and the module that made it (`HINSTANCE`).
    Win32 { hwnd: *mut std::ffi::c_void, hinstance: *mut std::ffi::c_void },
    Headless,
}

/// Which backend is running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Wayland,
    X11,
    Windows,
    Headless,
}

/// The connection to the windowing system. Owned by one thread (the UI thread).
pub struct Platform {
    backend: Box<dyn BackendImpl>,
    next_id: u64,
}

/// A window. Dropping it closes the window.
pub struct Window {
    imp: Box<dyn WindowImpl>,
}

/// Wakes the UI thread from any thread. Get one from [`Platform::waker`].
///
/// A blocked [`Platform::wait_events`] returns soon after [`Waker::wake`] is
/// called. The returned list may be empty.
#[derive(Clone)]
pub struct Waker {
    imp: Arc<dyn WakeImpl>,
}

impl Waker {
    /// Make the current or next `wait_events` call return without waiting.
    pub fn wake(&self) {
        self.imp.wake();
    }
}

impl fmt::Debug for Waker {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Waker")
    }
}

/// The buffer size for a logical size and a scale: `ceil(logical * scale)`,
/// at least 1x1. This is the size to pass to [`Window::present`].
pub fn physical_size(width: u32, height: u32, scale: f32) -> (u32, u32) {
    (scale_ceil(width, scale), scale_ceil(height, scale))
}

/// Device pixels to logical pixels for a window size, for window systems
/// that count in device pixels: rounded, at least 1.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn logical_size(px: u32, scale: f32) -> u32 {
    ((px as f32 / scale).round() as u32).max(1)
}

fn scale_ceil(v: u32, scale: f32) -> u32 {
    // An f32 scale is a little off: 1.1 is stored as 1.10000002, so 100 * 1.1
    // gives 110.0000024. Take off a tiny part before rounding up, or that
    // would become 111. The part is larger than the f32 error and smaller
    // than 1/120 pixel (the Wayland scale step) for all sizes up to 32767.
    let p = v as f64 * scale as f64;
    ((p - p * 2e-7).ceil().max(1.0)) as u32
}

impl Platform {
    /// Connect to the best available backend (see module docs).
    pub fn new() -> Result<Platform, Error> {
        Ok(Platform { backend: backend::select()?, next_id: 1 })
    }
    /// A backend that creates invisible windows and only produces events you inject (tests).
    pub fn headless() -> Platform {
        Platform { backend: Box::new(backend::headless::HeadlessBackend::new()), next_id: 1 }
    }
    pub fn backend(&self) -> Backend {
        self.backend.kind()
    }
    pub fn create_window(&mut self, desc: &WindowDesc) -> Result<Window, Error> {
        let id = WindowId(self.next_id);
        let imp = self.backend.create_window(id, desc)?;
        self.next_id += 1;
        Ok(Window { imp })
    }
    /// Wait up to `timeout` (None = forever) for events, then return all pending
    /// events. Returns immediately when events are already queued.
    ///
    /// Also returns (maybe with no events) after [`Waker::wake`].
    /// The headless backend never blocks forever: with `None` and nothing
    /// queued it returns at once, unless a [`Waker`] exists that could wake it.
    pub fn wait_events(&mut self, timeout: Option<std::time::Duration>) -> Vec<Event> {
        self.backend.wait_events(timeout)
    }
    /// Headless only: queue an event as if the system produced it.
    ///
    /// The headless backend also applies `Resized` to the window, so
    /// [`Window::size`] follows. Real backends accept the call too and return
    /// the event from the next `wait_events`.
    pub fn inject(&mut self, event: Event) {
        self.backend.inject(event);
    }
    /// How the user set up the desktop: dark or light, the accent color,
    /// less motion, more contrast. Cheap (the backend keeps the answer).
    /// When the user changes a setting, every window gets a
    /// [`Event::RedrawRequested`]: ask again when drawing, like
    /// [`Window::subpixel`].
    ///
    /// `RF_COLOR_SCHEME=dark` or `light` overrides the system's answer.
    pub fn appearance(&self) -> Appearance {
        self.backend.appearance().with_env()
    }
    /// Headless only: the user changed the desktop settings. Real
    /// backends ignore the call.
    pub fn inject_appearance(&mut self, appearance: Appearance) {
        self.backend.inject_appearance(appearance);
    }
    /// A handle that other threads can use to wake `wait_events`.
    pub fn waker(&self) -> Waker {
        Waker { imp: self.backend.waker() }
    }
}

impl Window {
    pub fn id(&self) -> WindowId {
        self.imp.id()
    }
    /// Current logical size and scale.
    pub fn size(&self) -> (u32, u32, f32) {
        self.imp.size()
    }
    /// Current scale factor (physical pixels per logical pixel).
    pub fn scale(&self) -> f32 {
        self.imp.size().2
    }
    /// The stripe layout of the screen the window is on: `RF_SUBPIXEL` when
    /// set, else what the window system reports (Wayland: `wl_output`
    /// geometry; X11: `Xft.rgba`; Windows: the ClearType settings). It can
    /// change when the window moves to
    /// another screen, so ask again when drawing.
    pub fn subpixel(&self) -> Subpixel {
        static FORCED: std::sync::OnceLock<Option<Subpixel>> = std::sync::OnceLock::new();
        FORCED.get_or_init(|| std::env::var("RF_SUBPIXEL").ok().and_then(|v| Subpixel::parse(&v))).unwrap_or_else(|| self.imp.subpixel())
    }
    /// The buffer size to present right now: [`physical_size`] of the
    /// logical size, or the exact size in device pixels where the window
    /// system counts in those (Windows: a window can be 1001 pixels wide
    /// at scale 1.5, which is no whole logical size).
    pub fn physical_size(&self) -> (u32, u32) {
        self.imp.physical_size()
    }
    pub fn set_title(&mut self, title: &str) {
        self.imp.set_title(title);
    }
    pub fn set_cursor(&mut self, cursor: CursorIcon) {
        self.imp.set_cursor(cursor);
    }
    /// Ask for a `RedrawRequested` event (coalesced; at most one per frame).
    pub fn request_redraw(&mut self) {
        self.imp.request_redraw();
    }
    /// Show a frame. `pixels`: premultiplied 0xAARRGGBB rows (`stride` in
    /// pixels), physical size `width x height`, normally `ceil(logical * scale)`.
    /// Copies the pixels; returns immediately.
    pub fn present(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32) -> Result<(), Error> {
        check_frame(pixels, width, height, stride)?;
        self.imp.present(pixels, width, height, stride)
    }
    pub fn raw_handle(&self) -> RawHandle {
        self.imp.raw_handle()
    }
    /// Headless only: the last presented frame as tightly packed rows
    /// (`pixels`, `width`, `height`). `None` before the first present and on
    /// real backends.
    pub fn last_frame(&self) -> Option<(Vec<u32>, u32, u32)> {
        self.imp.last_frame()
    }
    /// Puts `text` on the clipboard (the window becomes the owner of the
    /// clipboard; other apps can paste it as UTF-8 or Latin-1 text).
    ///
    /// Wayland only accepts this right after user input (a key press or a
    /// click on one of our windows); otherwise the compositor ignores it.
    pub fn set_clipboard(&mut self, text: &str) {
        self.imp.set_clipboard(text);
    }
    /// Asks for the clipboard text. The answer comes later from
    /// [`Platform::wait_events`] as [`Event::Clipboard`] for this window.
    /// Each call gets exactly one answer.
    pub fn request_clipboard(&mut self) {
        self.imp.request_clipboard();
    }
    /// Turns the input method on or off for this window. Turn it on while
    /// a text field has focus, off otherwise (then keys are plain keys,
    /// which shortcuts and games want). Off at first.
    pub fn set_ime_allowed(&mut self, allowed: bool) {
        self.imp.set_ime_allowed(allowed);
    }
    /// Where the caret (or the text being edited) is, in logical pixels
    /// relative to the window. The input method shows its candidate list
    /// next to this area. Cheap to call every frame: nothing is sent when
    /// the area did not change.
    pub fn set_ime_cursor_area(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.imp.set_ime_cursor_area(x, y, width, height);
    }
    /// Headless only: what the window asked of the input method so far.
    /// `None` on real backends.
    pub fn ime_state(&self) -> Option<ImeState> {
        self.imp.ime_state()
    }
}

/// Checks the arguments of `present` so backends can index without checks.
fn check_frame(pixels: &[u32], width: u32, height: u32, stride: u32) -> Result<(), Error> {
    if width == 0 || height == 0 {
        return Err(Error(format!("present: empty frame {width}x{height}")));
    }
    if width > 32767 || height > 32767 {
        return Err(Error(format!("present: frame {width}x{height} is too large")));
    }
    if stride < width {
        return Err(Error(format!("present: stride {stride} is smaller than width {width}")));
    }
    let need = stride as usize * (height as usize - 1) + width as usize;
    if pixels.len() < need {
        return Err(Error(format!(
            "present: {} pixels given, {need} needed for {width}x{height} with stride {stride}",
            pixels.len()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_size_rounds_up() {
        assert_eq!(physical_size(100, 50, 1.0), (100, 50));
        assert_eq!(physical_size(100, 50, 2.0), (200, 100));
        assert_eq!(physical_size(101, 33, 1.5), (152, 50));
        assert_eq!(physical_size(801, 601, 1.25), (1002, 752));
        // f32 noise must not push exact products up by one.
        assert_eq!(physical_size(100, 1000, 1.1), (110, 1100));
        assert_eq!(physical_size(1280, 800, 1.2), (1536, 960));
        assert_eq!(physical_size(0, 0, 1.0), (1, 1));
    }

    #[test]
    fn logical_sizes() {
        assert_eq!(logical_size(1600, 2.0), 800);
        assert_eq!(logical_size(1001, 1.25), 801);
        assert_eq!(logical_size(0, 1.0), 1);
    }

    #[test]
    fn subpixel_rotation() {
        assert_eq!(Subpixel::Rgb.rotated(0), Subpixel::Rgb);
        assert_eq!(Subpixel::Rgb.rotated(1), Subpixel::VerticalRgb);
        assert_eq!(Subpixel::Rgb.rotated(2), Subpixel::Bgr);
        assert_eq!(Subpixel::Rgb.rotated(3), Subpixel::VerticalBgr);
        assert_eq!(Subpixel::Bgr.rotated(1), Subpixel::VerticalBgr);
        assert_eq!(Subpixel::VerticalBgr.rotated(1), Subpixel::Rgb);
        assert_eq!(Subpixel::None.rotated(1), Subpixel::None);
        assert_eq!(Subpixel::Unknown.rotated(3), Subpixel::Unknown);
    }

    #[test]
    fn present_checks_arguments() {
        assert!(check_frame(&[0; 6], 3, 2, 3).is_ok());
        assert!(check_frame(&[0; 7], 3, 2, 4).is_ok());
        assert!(check_frame(&[0; 6], 3, 2, 4).is_err());
        assert!(check_frame(&[0; 6], 3, 2, 2).is_err());
        assert!(check_frame(&[], 0, 0, 0).is_err());
    }
}
