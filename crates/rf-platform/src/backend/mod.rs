//! Backends. This is the only place that knows which OS we run on.
//!
//! Every backend implements [`BackendImpl`] (the connection) and
//! [`WindowImpl`] (one window). `Platform` and `Window` in `lib.rs` hold them
//! as boxed trait objects, so the public API has no `#[cfg]` at all.
//!
//! # How to add a backend for a new OS
//!
//! 1. Write `src/backend/<name>.rs` (or `<name>/mod.rs`). Implement
//!    `BackendImpl` and `WindowImpl` there. `headless.rs` is the smallest
//!    example. Give the backend a `connect() -> Result<Self, Error>`.
//! 2. Add the module below with its `#[cfg(target_os = "...")]` gate.
//! 3. Add one `#[cfg]` block for it in [`native`] (and a name in
//!    [`select`] if `RF_PLATFORM` should be able to force it).
//! 4. If the backend needs new public variants, add them to `Backend` and
//!    `RawHandle` in `lib.rs`. Do not gate them: every OS sees every variant.
//!
//! Nothing else in the crate changes. The full checklist (events, units,
//! idle cost, docs) is in `docs/DESIGN.md`, "Adding a platform".

use std::sync::Arc;
use std::time::Duration;

use crate::{
    AppEvent, Appearance, Backend, CursorIcon, DragAction, DragIcon, DragState, Error, Event, FrameTime, ImeState, MimeData, Monitor, RawHandle,
    Selection, Subpixel, WindowDesc, WindowId,
};
use clipboard::Want;

// Shared by the backends (pure Rust, no OS calls).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) mod clipboard;
pub(crate) mod frame_clock;
mod ime;
pub(crate) mod loop_log;
mod pacer;
mod pointer_lock;
mod popup;
mod touch;
mod win_pointer;
mod win_formats;
pub mod headless;

#[cfg(target_os = "linux")]
mod linux_appearance;
#[cfg(target_os = "linux")]
mod linux_life;
#[cfg(target_os = "linux")]
mod linux_sys;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple; // what the macOS and iOS backends share
#[cfg(target_os = "macos")]
mod macos; // AppKit through the Objective-C runtime (rf-objc)
#[cfg(target_os = "ios")]
mod ios; // UIKit through the Objective-C runtime (rf-objc); see `crate::launch`
#[cfg(target_os = "android")]
mod android; // the NDK's native activity; exports ANativeActivity_onCreate
#[cfg(target_arch = "wasm32")]
pub(crate) mod web; // a canvas in a browser, through web/renderfi.js

/// See `crate::system_log`.
pub(crate) fn system_log(_text: &str) {
    #[cfg(target_os = "ios")]
    ios::system_log(_text);
}

/// See `crate::launch`.
#[cfg(target_os = "ios")]
pub(crate) fn launch_ios(main: Box<dyn FnOnce() -> i32>) -> ! {
    ios::launch(main)
}


/// One notch of a mouse wheel, in logical pixels (`Event::Wheel`). The
/// same on every backend.
#[cfg_attr(not(any(target_os = "linux", target_os = "windows", target_arch = "wasm32")), allow(dead_code))]
pub(crate) const WHEEL_NOTCH_PX: f32 = 48.0;

/// Prints a debug line to stderr when `RF_PLATFORM_LOG` is set. The example
/// uses this to show configure, present and frame callback activity. On
/// iOS the line also goes to the system log (`log_line`).
#[allow(unused_macros)]
macro_rules! trace {
    ($($arg:tt)*) => {
        if $crate::backend::log_enabled() {
            $crate::backend::log_line(format_args!($($arg)*));
        }
    };
}
#[allow(unused_imports)]
pub(crate) use trace;

/// One line of `trace!`. A device's stderr goes nowhere unless the app was
/// started with a console (`build_ios.sh --log`), so on iOS the line also
/// goes to the system log, where the Console app and `log stream` see it.
#[allow(dead_code)]
pub(crate) fn log_line(args: std::fmt::Arguments) {
    eprintln!("[rf-platform] {args}");
    #[cfg(target_os = "ios")]
    ios::system_log(&format!("[rf-platform] {args}"));
}

#[allow(dead_code)]
pub(crate) fn log_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| rf_util::env::on("RF_PLATFORM_LOG"))
}

/// `RF_FRAME_CLOCK=timer`: frame events come from a timer at the refresh
/// rate, not from the display (to rule the display's events out when
/// frames stutter).
#[allow(dead_code)]
pub(crate) fn timer_clock_forced() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| rf_util::env::choice("RF_FRAME_CLOCK") == Some("timer"))
}

/// `RF_MAX_FPS=n`: the frame clock asks the display for at most `n`
/// frames per second (macOS: the display link's frame rate range, and
/// the timer). `None`: as many as the display has.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn max_fps() -> Option<u32> {
    static FPS: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *FPS.get_or_init(|| rf_util::env::number::<u32>("RF_MAX_FPS").filter(|n| (1..=1000).contains(n)))
}

/// Adds `event` to the events of this turn. Pointer motion is merged: a
/// `PointerMoved` right after a `PointerMoved` of the same window takes its
/// place (only the newest position counts), and a `PointerDelta` right
/// after a `PointerDelta` of the same window adds to it (no motion is
/// lost). A mouse that reports 1000 or 8000 times a second then gives one
/// motion event between two other events, not hundreds: the list stays
/// short and a key press behind the motion is handled in the same turn.
/// Motion is never merged across another event, so the order of moves,
/// clicks and keys stays the same.
#[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
pub(crate) fn push_event(events: &mut Vec<Event>, event: Event) {
    match (events.last_mut(), event) {
        (Some(Event::PointerMoved { window: last, x, y }), Event::PointerMoved { window, x: nx, y: ny }) if *last == window => {
            (*x, *y) = (nx, ny);
        }
        (Some(Event::PointerDelta { window: last, dx, dy }), Event::PointerDelta { window, dx: ndx, dy: ndy }) if *last == window => {
            (*dx, *dy) = (*dx + ndx, *dy + ndy);
        }
        (_, event) => events.push(event),
    }
}

/// Counts what happens in the event loop, by kind, and gives the counts
/// once a second, for `RF_PLATFORM_LOG` lines like "120 display frames/s".
/// One line a second, however fast the loop runs. `Copy`, so it fits in
/// a `Cell`.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(crate) struct Tally<const N: usize> {
    since: Option<rf_util::time::Instant>,
    counts: [u32; N],
}

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
impl<const N: usize> Tally<N> {
    pub const fn new() -> Self {
        Tally { since: None, counts: [0; N] }
    }

    /// Counts one of kind `kind`. Once a second has passed since the
    /// first count, gives the seconds and the counts, and starts again.
    pub fn add(&mut self, kind: usize, now: rf_util::time::Instant) -> Option<(f64, [u32; N])> {
        let since = *self.since.get_or_insert(now);
        self.counts[kind] += 1;
        let secs = now.saturating_duration_since(since).as_secs_f64();
        if secs < 1.0 {
            return None;
        }
        let counts = self.counts;
        *self = Tally::new();
        Some((secs, counts))
    }
}

/// One connection to a windowing system.
pub trait BackendImpl {
    fn kind(&self) -> Backend;
    /// `id` is already unique. The backend must use it in all events of the window.
    fn create_window(&mut self, id: WindowId, desc: &WindowDesc) -> Result<Box<dyn WindowImpl>, Error>;
    /// See `Platform::wait_events`.
    fn wait_events(&mut self, timeout: Option<Duration>) -> Vec<Event>;
    /// Queue `event` so the next `wait_events` returns it.
    fn inject(&mut self, event: Event);
    /// See `Platform::inject_drop`. Real backends queue a drop of the first item.
    fn inject_drop(&mut self, window: WindowId, x: f32, y: f32, data: &MimeData) {
        let data = data.items.first().cloned();
        self.inject(Event::Drop { window, x, y, action: DragAction::Copy, data });
    }
    /// A handle that makes `wait_events` return. Must work from any thread.
    fn waker(&self) -> Arc<dyn WakeImpl>;
    /// See `Platform::appearance`. Must be cheap: keep the answer, and
    /// read the settings again only when the system says they changed
    /// (then also queue a `RedrawRequested` for every window).
    fn appearance(&self) -> Appearance {
        Appearance::default()
    }
    /// See `Platform::set_preferred_dark`. Only the Windows backend
    /// takes it.
    fn set_preferred_dark(&mut self, _dark: Option<bool>) {}
    /// See `Platform::preferred_dark_calls`. Only the headless backend
    /// records the calls.
    fn preferred_dark_calls(&self) -> Vec<Option<bool>> {
        Vec::new()
    }
    /// See `Platform::inject_appearance`. Only the headless backend
    /// takes it.
    fn inject_appearance(&mut self, _appearance: Appearance) {}
    /// See `Platform::inject_materials`. Only the headless backend takes it.
    fn inject_materials(&mut self, _has: &[crate::Material]) {}
    /// See `Platform::inject_subpixel`. Only the headless backend takes it.
    fn inject_subpixel(&mut self, _window: WindowId, _subpixel: Subpixel) {}
    /// See `Platform::inject_safe_area`. Only the headless backend takes it.
    fn inject_safe_area(&mut self, _window: WindowId, _insets: [f32; 4]) {}
    /// See `Platform::inject_keyboard`. Only the headless backend takes it.
    fn inject_keyboard(&mut self, _window: WindowId, _rect: Option<[f32; 4]>, _slide: (f32, [f32; 4])) {}
    /// See `Platform::wakes`. Only the headless backend counts them.
    fn wakes(&self) -> u64 {
        0
    }
    /// See `Platform::set_virtual_clock`. Only the headless backend takes it.
    fn set_virtual_clock(&mut self, _interval: Duration) {}
    /// See `Platform::advance_clock`. Only the headless backend takes it.
    fn advance_clock(&mut self, _by: Duration) {}
    /// See `Platform::set_display_silent`. Only the headless backend takes it.
    fn set_display_silent(&mut self, _silent: bool) {}
    /// See `Platform::display_ticker`. Only the headless backend has one.
    fn display_ticker(&self) -> Option<Arc<dyn TickImpl>> {
        None
    }
    /// See `Platform::set_app_handler`.
    fn set_app_handler(&self, handler: Box<dyn Fn(AppEvent)>) {
        drop(handler);
    }
    /// See `Platform::monitors`.
    fn monitors(&self) -> Vec<Monitor> {
        Vec::new()
    }
    /// See `Platform::inject_monitors`. Only the headless backend takes it.
    fn inject_monitors(&mut self, _monitors: Vec<Monitor>) {}
    /// See `Platform::online`. Must be cheap.
    fn online(&self) -> bool {
        true
    }
    /// See `Platform::haptic`. False: this system has no haptics.
    fn haptic(&self, _haptic: crate::Haptic) -> bool {
        false
    }
    /// True when this system can play haptics (`Platform::haptic` does
    /// not return false).
    fn has_haptics(&self) -> bool {
        false
    }
    /// Plays `haptic` after `delay` with a timer of the system. `None`: the
    /// backend has no such timer, and `Platform` plays it from its loop.
    fn haptic_after(&self, _haptic: crate::Haptic, _delay: Duration) -> Option<bool> {
        None
    }
    /// See `Platform::prepare_haptic`. False: nothing to get ready.
    fn prepare_haptic(&self, _haptic: crate::Haptic) -> bool {
        false
    }
    /// See `Platform::haptic_calls`. Only the headless backend records them.
    fn haptic_calls(&self) -> Vec<crate::Haptic> {
        Vec::new()
    }
    /// See `Platform::set_prevent_quit` (`crate::quit_prevented` has the
    /// value): for backends that must tell the system at once (the web).
    fn set_prevent_quit(&self, _prevent: bool) {}
    /// Start (`true`) or stop the device's motion sensor (see
    /// `Platform::want_device_tilt`). A reading wakes the loop. False:
    /// this system has no such sensor.
    fn set_device_tilt(&mut self, _on: bool) -> bool {
        false
    }
    /// See `Platform::device_tilt`. Must be cheap.
    fn device_tilt(&self) -> Option<[f32; 2]> {
        None
    }
    /// See `Platform::device_tilt_running`.
    fn device_tilt_running(&self) -> bool {
        false
    }
    /// See `Platform::inject_device_tilt`. Only the headless backend takes it.
    fn inject_device_tilt(&mut self, _tilt: Option<[f32; 2]>) {}
}

/// One window. Dropping it closes the window. It must stay safe to use
/// after the backend that made it was dropped.
pub trait WindowImpl {
    fn id(&self) -> WindowId;
    /// Logical width, logical height, scale.
    fn size(&self) -> (u32, u32, f32);
    /// The size of the buffer to present, in device pixels. Backends
    /// whose window system counts in device pixels give the exact size.
    fn physical_size(&self) -> (u32, u32) {
        let (w, h, s) = self.size();
        crate::physical_size(w, h, s)
    }
    /// The stripe layout of the screen the window is on, when known.
    fn subpixel(&self) -> Subpixel {
        Subpixel::Unknown
    }
    /// See `Window::safe_area`.
    fn safe_area(&self) -> [f32; 4] {
        [0.0; 4]
    }
    /// See `Window::keyboard_rect`.
    fn keyboard_rect(&self) -> Option<[f32; 4]> {
        None
    }
    /// See `Window::keyboard_slide`.
    fn keyboard_slide(&self) -> (f32, [f32; 4]) {
        (0.0, [0.0; 4])
    }
    /// Where the window is on the screen (see `Window::position`). X11:
    /// the content's corner, as `screen_position` gives it.
    fn position(&self) -> Option<(i32, i32)> {
        self.screen_position()
    }
    fn set_title(&mut self, title: &str);
    /// See `Window::is_transparent`.
    fn transparent(&self) -> bool {
        false
    }
    /// See `Window::set_material`.
    fn set_material(&mut self, _material: crate::Material) {}
    /// See `Window::material`: what the window shows, not what was asked.
    fn material(&self) -> crate::Material {
        crate::Material::None
    }
    /// See `Window::set_size`: logical, at least 1x1.
    fn set_size(&mut self, _width: u32, _height: u32) {}
    /// See `Window::set_min_size`.
    fn set_min_size(&mut self, _size: Option<(u32, u32)>) {}
    /// See `Window::set_position`.
    fn set_position(&mut self, _x: i32, _y: i32) {}
    /// See `Window::set_visible`.
    fn set_visible(&mut self, _visible: bool) {}
    fn is_visible(&self) -> bool {
        true
    }
    /// See `Window::focus`.
    fn focus(&mut self) {}
    /// See `Window::set_fullscreen`.
    fn set_fullscreen(&mut self, _fullscreen: bool) {}
    fn is_fullscreen(&self) -> bool {
        false
    }
    /// See `Window::set_maximized`.
    fn set_maximized(&mut self, _maximized: bool) {}
    fn is_maximized(&self) -> bool {
        false
    }
    /// The top left corner on the screen in device pixels, when the
    /// window system tells (X11). Wayland does not.
    fn screen_position(&self) -> Option<(i32, i32)> {
        None
    }
    fn set_cursor(&mut self, cursor: CursorIcon);
    /// See `Window::set_pointer_lock`. The backend must also end the lock
    /// when the window loses the focus, with `Event::PointerLockChanged`.
    fn set_pointer_lock(&mut self, lock: bool) -> bool;
    /// See `Window::pointer_locked`.
    fn pointer_locked(&self) -> bool;
    fn request_redraw(&mut self);
    /// See `Window::request_frame`. A backend keeps a
    /// `frame_clock::DisplayClock` per window and feeds it.
    fn request_frame(&mut self) -> Option<FrameTime>;
    /// See `Window::will_present`: a frame of `width x height` device
    /// pixels is on its way. Tell the frame clock
    /// (`DisplayClock::presented`), so the next request waits for the
    /// display.
    fn will_present(&mut self, width: u32, height: u32);
    /// See `Window::frame_count`.
    fn frame_count(&self) -> u64 {
        0
    }
    /// See `Window::frame_interval`.
    fn frame_interval(&self) -> Duration {
        frame_clock::DEFAULT_FRAME_INTERVAL
    }
    /// See `Window::set_frame_waitable`.
    fn set_frame_waitable(&mut self, _handle: Option<*mut std::ffi::c_void>) {}
    /// The arguments were checked by `Window::present`: `width`, `height` > 0,
    /// `stride >= width`, and `pixels` is long enough.
    fn present(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32) -> Result<(), Error>;
    /// See `Window::present_damaged` (the frame was checked as for
    /// `present`; the boxes were not: cut them with `DamageRect::inside`).
    /// A backend that keeps nothing of the last frame copies everything.
    fn present_damaged(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32, _damage: &[crate::DamageRect]) -> Result<(), Error> {
        self.present(pixels, width, height, stride)
    }
    fn raw_handle(&self) -> RawHandle;
    /// See `Window::is_ready`. Backends whose windows can always draw keep
    /// the default.
    fn ready(&self) -> bool {
        true
    }
    /// See `Window::frame_presented`: a frame was shown without `present`
    /// (a GPU swapchain): tell the window's frame clock
    /// (`DisplayClock::presented`), and open popups that wait for the
    /// window's first frame (Wayland). `at`: when the present returned.
    fn presented(&mut self, at: rf_util::time::Instant);
    /// See `Window::export_handle`. `None` by default (no handle).
    fn export_handle(&self) -> Option<String> {
        None
    }
    /// Only the headless backend keeps frames.
    fn last_frame(&self) -> Option<(Vec<u32>, u32, u32)> {
        None
    }
    /// Own `selection` with `data` (all its formats; see
    /// `clipboard::offer_targets`).
    fn set_selection(&mut self, selection: Selection, data: MimeData);
    /// Must lead to exactly one answer for this window (`Event::Clipboard`
    /// for `Want::Text`, else `Event::ClipboardData`), also when there is
    /// no clipboard or the transfer fails. `clipboard::Answer` makes it.
    fn request_selection(&mut self, selection: Selection, want: Want);
    /// Answer the drag over this window: take `mime` with `action`, or refuse.
    fn accept_drop(&mut self, mime: Option<&str>, action: DragAction);
    /// `actions` is not empty.
    fn start_drag(&mut self, data: MimeData, actions: &[DragAction], icon: Option<&DragIcon>);
    /// Only the headless backend records this.
    fn drag_state(&self) -> Option<DragState> {
        None
    }
    fn set_ime_allowed(&mut self, allowed: bool);
    /// See `Window::reset_ime`.
    fn reset_ime(&mut self) {}
    /// See `Window::set_text_input` (only called when the hints changed).
    fn set_text_input(&mut self, _hints: &crate::TextInputHints) {}
    /// See `Window::takes_autofill`.
    fn takes_autofill(&self) -> bool {
        false
    }
    /// See `Window::set_autofill` (only called when something changed).
    fn set_autofill(&mut self, _state: &rf_util::autofill::FormState) {}
    /// Only the headless backend records this.
    fn autofill_log(&self) -> Option<Vec<crate::autofill::Op>> {
        None
    }
    /// Logical pixels.
    fn set_ime_cursor_area(&mut self, x: f32, y: f32, width: f32, height: f32);
    /// Only the headless backend records this.
    fn ime_state(&self) -> Option<ImeState> {
        None
    }
}

/// The part of a `Waker` that a backend provides.
pub trait WakeImpl: Send + Sync {
    fn wake(&self);
}

/// See `DisplayTicker`.
pub trait TickImpl: Send + Sync {
    fn tick(&self, by: Duration);
}

/// Picks the backend for `Platform::new`. This is the one place where
/// backend selection happens.
pub fn select() -> Result<Box<dyn BackendImpl>, Error> {
    let forced = rf_util::env::text("RF_PLATFORM").unwrap_or_default().to_ascii_lowercase();
    match forced.as_str() {
        "" | "auto" => native(None),
        "headless" => Ok(Box::new(headless::HeadlessBackend::new())),
        name => native(Some(name)),
    }
}

/// Connects to a native backend of this OS. `forced` is the value of
/// `RF_PLATFORM` when it names a native backend.
fn native(forced: Option<&str>) -> Result<Box<dyn BackendImpl>, Error> {
    #[cfg(target_os = "linux")]
    {
        let has = |var: &str| std::env::var_os(var).is_some_and(|v| !v.is_empty());
        let wayland = || wayland::WaylandBackend::connect().map(|b| Box::new(b) as Box<dyn BackendImpl>);
        let x11 = || x11::X11Backend::connect().map(|b| Box::new(b) as Box<dyn BackendImpl>);
        match forced {
            Some("wayland") => wayland(),
            Some("x11") => x11(),
            Some(other) => Err(unknown(other, "wayland, x11, headless")),
            None if has("WAYLAND_DISPLAY") || has("WAYLAND_SOCKET") => match wayland() {
                Ok(b) => Ok(b),
                // Wayland failed (for example a missing library). Try X11
                // (XWayland) before giving up, but report the Wayland error.
                Err(e) if has("DISPLAY") => x11().map_err(|x| Error(format!("{e}; X11 fallback: {x}"))),
                Err(e) => Err(e),
            },
            None if has("DISPLAY") => x11(),
            None => Err(Error(
                "no display found: WAYLAND_DISPLAY and DISPLAY are not set (use Platform::headless() for tests)"
                    .into(),
            )),
        }
    }

    #[cfg(target_os = "windows")]
    {
        match forced {
            None | Some("windows") => Ok(Box::new(windows::WindowsBackend::connect()?)),
            Some(other) => Err(unknown(other, "windows, headless")),
        }
    }

    #[cfg(target_os = "macos")]
    {
        match forced {
            None | Some("macos") => Ok(Box::new(macos::MacosBackend::connect()?)),
            Some(other) => Err(unknown(other, "macos, headless")),
        }
    }

    #[cfg(target_arch = "wasm32")]
    {
        match forced {
            None | Some("web") => Ok(Box::new(web::WebBackend::connect()?)),
            Some(other) => Err(unknown(other, "web, headless")),
        }
    }

    #[cfg(target_os = "ios")]
    {
        match forced {
            None | Some("ios") => Ok(Box::new(ios::IosBackend::connect()?)),
            Some(other) => Err(unknown(other, "ios, headless")),
        }
    }

    #[cfg(target_os = "android")]
    {
        match forced {
            None | Some("android") => Ok(Box::new(android::AndroidBackend::connect()?)),
            Some(other) => Err(unknown(other, "android, headless")),
        }
    }

    // Add each new OS to this list when its block above exists.
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos", target_os = "ios", target_os = "android", target_arch = "wasm32")))]
    {
        match forced {
            Some(other) => Err(unknown(other, "headless")),
            None => Err(Error(
                "rf-platform has no native backend for this OS yet (use Platform::headless() or RF_PLATFORM=headless)"
                    .into(),
            )),
        }
    }
}

fn unknown(name: &str, known: &str) -> Error {
    Error(format!("RF_PLATFORM={name}: unknown backend on this OS (known: {known})"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Key, Modifiers};

    #[test]
    fn push_event_merges_motion_but_keeps_the_order() {
        let (a, b) = (WindowId(1), WindowId(2));
        let key = Event::Key { window: a, key: Key::Escape, pressed: true, repeat: false, mods: Modifiers::default() };
        let mut events = Vec::new();
        for i in 0..1000 {
            push_event(&mut events, Event::PointerMoved { window: a, x: i as f32, y: 1.0 });
        }
        push_event(&mut events, key.clone());
        push_event(&mut events, Event::PointerMoved { window: a, x: 5.0, y: 5.0 });
        // another window's motion is not merged into this one's
        push_event(&mut events, Event::PointerMoved { window: b, x: 6.0, y: 6.0 });
        for _ in 0..1000 {
            push_event(&mut events, Event::PointerDelta { window: b, dx: 0.5, dy: -1.0 });
        }
        assert_eq!(
            events,
            [
                Event::PointerMoved { window: a, x: 999.0, y: 1.0 },
                key,
                Event::PointerMoved { window: a, x: 5.0, y: 5.0 },
                Event::PointerMoved { window: b, x: 6.0, y: 6.0 },
                // the deltas add up: no motion is lost
                Event::PointerDelta { window: b, dx: 500.0, dy: -1000.0 },
            ]
        );
    }
}
