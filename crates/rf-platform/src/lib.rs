//! rf-platform: native windows, input and presentation, without crates.
//!
//! Optional: the renderfi core also runs embedded (the host passes surfaces and
//! input events). This crate is the standalone path for desktop apps.
//!
//! Backends: Linux Wayland (primary), Linux X11 (fallback; selected when
//! WAYLAND_DISPLAY is unset or RF_PLATFORM=x11), Windows (Win32; see
//! `docs/platforms/windows.md`), macOS (AppKit; see
//! `docs/platforms/macos.md`), iOS and iPadOS (UIKit; see
//! `docs/platforms/ios.md`; start the app with [`launch`]), the web,
//! headless (tests). Android comes later behind the same API.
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
//! - `RF_PLATFORM`: `wayland`, `x11`, `windows`, `macos`, `ios`, `web` or
//!   `headless`. Forces a backend.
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
//! [`Window::set_clipboard_data`] and [`Window::request_clipboard_data`]
//! move other formats ([`MimeData`]: HTML, PNG images, file lists) and use
//! the primary selection too ([`Selection::Primary`], the middle-click
//! paste of Linux).
//!
//! # Drag and drop
//!
//! Into a window: [`Event::DragEnter`], [`Event::DragMove`] and
//! [`Event::DragLeave`] follow a drag from another app (or another of our
//! windows). Answer each enter and move with [`Window::accept_drop`]: the
//! format you take, and copy or move. When the user drops, the data of
//! that format arrives as [`Event::Drop`].
//!
//! Out of a window: [`Window::start_drag`] while a mouse button is held
//! (usually when a drag inside the app leaves the window). The system owns
//! the pointer until the drop; [`Event::DragEnded`] says what the target did.
//!
//! # Several windows
//!
//! A platform serves any number of windows. Every event names its window
//! ([`Event::window`]). [`WindowDesc::popup`] makes a popup (a menu that may
//! reach out of its parent window).
//!
//! Input methods (for Chinese, Japanese, Korean and more) are off until a
//! text field has focus: call [`Window::set_ime_allowed`] then, and
//! [`Window::set_ime_cursor_area`] whenever the caret moves, so the
//! candidate list appears next to it. The input method then sends
//! [`Event::ImePreedit`] (text being composed), [`Event::Text`]
//! (committed text, in place of the composition) and [`Event::ImeFinish`]
//! (the composition stays as it is). When the app ends a composition
//! itself (its field lost the focus), it calls [`Window::reset_ime`].
//!
//! - `RF_PLATFORM_LOG=1`: print backend activity (configure, present, frame
//!   callbacks; once a second the display's callback rate and why the
//!   loop woke up) to stderr.
//! - `RF_MAX_FPS=n` (macOS): ask the display for at most `n` frames per
//!   second. (On every platform rf-app's frame clock caps the frames of
//!   animations with it.)
//!
//! # The app's life
//!
//! [`Event::Lifecycle`] says when a window is shown or hidden (minimized,
//! covered, another virtual desktop) and when the app as a whole is
//! frozen by a system sleep, resumed, asked to quit, goes on or off line
//! or is low on memory ([`Lifecycle`]; app-wide changes come with
//! [`WindowId::APP`]). [`Platform::set_prevent_quit`] refuses the
//! system's quit while the app has unsaved work, where the system allows
//! it. [`Platform::monitors`] lists the screens, to check a saved window
//! place. Each backend says what its system tells: see
//! `docs/guide/app-lifecycle.md` and the platform notes.
//!
//! # Pointer lock
//!
//! [`Window::set_pointer_lock`] hides the cursor, holds it in place and
//! sends the raw motion of the mouse as [`Event::PointerDelta`]: for a
//! camera that turns as far as the hand moves, and for drags without an
//! end. [`Event::PointerLockChanged`] tells when the system ends the lock.

use std::cell::RefCell;
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::Arc;

mod app_mode;
mod appearance;
pub mod autofill;
mod backend;
mod data;
mod keycode;
mod keysym;
mod locale;
mod tilt;
mod utf16;
mod vkey;

pub use rf_util::Material;
pub use rf_util::{Capitalize, EnterKey, Keyboard, TextInputHints};
pub use locale::{SystemLocales, from_posix_env, locales_serial, posix_to_bcp47, system_locales};
pub use data::{DataItem, DragAction, DragIcon, MimeData, Selection, mime, same_mime};

/// The web backend's own calls: the driver of an app's loop (a browser
/// never lets a program wait, see `backend/web/mod.rs`), the console, and
/// text that the browser draws with its own fonts.
#[cfg(target_arch = "wasm32")]
pub mod web {
    pub use crate::backend::web::{TextFlags, TextPixels, can_draw_text, draw_text, log, measure_text, set_driver, set_timeout, storage_get, storage_set};
}

use backend::clipboard::Want;
use backend::{BackendImpl, WakeImpl, WindowImpl};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowId(pub u64);

/// The keyboard of iOS slides with its own curve (UIKit's curve 7, a
/// spring); this cubic Bezier is near it (`Window::keyboard_slide`).
pub const KEYBOARD_CURVE_IOS: [f32; 4] = [0.38, 0.7, 0.125, 1.0];
/// The curve of the keyboard's insets animation on Android.
pub const KEYBOARD_CURVE_ANDROID: [f32; 4] = [0.2, 0.0, 0.0, 1.0];
/// A browser tells no time for the keyboard's slide: the web build slides
/// this many seconds, with ease-out.
pub const KEYBOARD_SLIDE_WEB: f32 = 0.25;

impl WindowId {
    /// The window of events for the app as a whole
    /// ([`Event::Lifecycle`] with an app-wide [`Lifecycle`]). No real
    /// window has this id, so code that hands events to the window they
    /// name passes them by.
    pub const APP: WindowId = WindowId(0);
}

/// What happens to the app or to one of its windows: the web's Page
/// Visibility and Page Lifecycle APIs for a native app. Comes as
/// [`Event::Lifecycle`]. See `docs/guide/app-lifecycle.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lifecycle {
    /// The window can be seen again (`visibilitychange` to `visible`).
    Shown,
    /// The window cannot be seen: it is minimized, fully covered by other
    /// windows (where the window system tells), on another virtual
    /// desktop, or the tab of the page is in the background
    /// (`visibilitychange` to `hidden`). Draw nothing until `Shown`.
    Hidden,
    /// The app as a whole: the system goes to sleep, or the browser
    /// freezes the page (`freeze`). Timers stop. Save what must not get
    /// lost.
    Freeze,
    /// The app as a whole: the system woke up, or the browser thaws the
    /// page (`resume`). Times jumped: check timers and connections.
    Resume,
    /// The app as a whole: the system is low on memory. Drop caches.
    LowMemory,
    /// The app as a whole: the system or the user asks the app to quit
    /// (log out, shut down, Cmd+Q, the tab or the browser closes:
    /// `beforeunload` and `pagehide`). Save now. When
    /// [`Platform::set_prevent_quit`] is on, the platform refuses the quit
    /// where the system allows it; the app then asks the user and quits
    /// by itself.
    QuitRequested,
    /// The app as a whole: the network can be reached again (`online`).
    Online,
    /// The app as a whole: the network cannot be reached (`offline`).
    Offline,
}

impl Lifecycle {
    /// True for the changes of one window (`Shown`, `Hidden`); the others
    /// are for the whole app and come with [`WindowId::APP`].
    pub fn is_window(self) -> bool {
        matches!(self, Lifecycle::Shown | Lifecycle::Hidden)
    }
}

/// A screen of the system, for placing windows: see
/// [`Platform::monitors`]. The units are those of [`Window::position`].
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    /// The system's name of the screen ("DP-1", `\\.\DISPLAY1`, "Built-in
    /// Retina Display"): stays the same while the screen is plugged in.
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// The size in logical pixels (the units of [`WindowDesc::width`]).
    pub logical_size: (u32, u32),
    /// Device pixels per logical pixel.
    pub scale: f32,
    /// The main screen (where new windows open).
    pub primary: bool,
}

impl Monitor {
    /// True when this screen shows at least a corner of `min` units of the
    /// rectangle (`x`, `y`, `width`, `height`) in both directions: enough
    /// to grab a window there.
    pub fn shows(&self, x: i32, y: i32, width: u32, height: u32, min: u32) -> bool {
        let (x0, y0) = (x.max(self.x) as i64, y.max(self.y) as i64);
        let x1 = (x as i64 + width as i64).min(self.x as i64 + self.width as i64);
        let y1 = (y as i64 + height as i64).min(self.y as i64 + self.height as i64);
        x1 - x0 >= (min.min(width)) as i64 && y1 - y0 >= (min.min(height)) as i64
    }
}

#[derive(Clone, Debug)]
pub struct WindowDesc {
    pub title: String,
    /// Logical size.
    pub width: u32,
    pub height: u32,
    pub resizable: bool,
    /// Wayland app_id / X11 WM_CLASS.
    pub app_id: String,
    /// Makes a popup of another window instead of a normal window.
    pub popup: Option<Popup>,
    /// Where the window goes on the screen: a value that
    /// [`Window::position`] gave before (the units are the window
    /// system's). `None`: the window system chooses. Wayland always chooses
    /// (a client cannot place its windows there); popups use their anchor.
    pub position: Option<(i32, i32)>,
    /// The smallest logical size the user can make the window. `None`: no
    /// limit of our own. See [`Window::set_min_size`].
    pub min_size: Option<(u32, u32)>,
    /// A title bar and a frame from the window system. False: none (a
    /// splash screen, or an app that draws its own). Popups never have one.
    pub decorations: bool,
    /// The window can show what is behind it: pixels with an alpha below 1
    /// let the desktop through. It cannot be changed later. Draw frames
    /// with a transparent clear color and premultiplied alpha.
    /// [`Window::is_transparent`] says whether the window system could do
    /// it (X11 needs a compositing manager and a 32 bit visual).
    pub transparent: bool,
    /// What the OS draws behind the transparent parts: see [`Material`]
    /// and [`Window::set_material`]. Needs `transparent`.
    pub material: Material,
    /// The window fills the screen from the start ([`Window::set_fullscreen`]).
    /// On a phone the system's bars hide (Android's immersive mode, iOS's
    /// status bar and home indicator); a swipe from the edge shows them for
    /// a moment.
    pub fullscreen: bool,
}

impl Default for WindowDesc {
    fn default() -> Self {
        WindowDesc {
            title: "renderfi".into(),
            width: 1280,
            height: 800,
            resizable: true,
            app_id: "renderfi".into(),
            popup: None,
            position: None,
            min_size: None,
            decorations: true,
            transparent: false,
            material: Material::None,
            fullscreen: false,
        }
    }
}

/// A popup: a window without a frame, placed next to a rectangle of its
/// parent (a menu below its button, a context menu at the pointer). It
/// may reach out of the parent, and the window system moves it (flips it
/// above or to the left, or slides it) to keep it on the screen.
///
/// `width` and `height` of the [`WindowDesc`] are its size. A press in
/// another window of the app closes it (the backend sends
/// [`Event::CloseRequested`] before the press; the app then drops the
/// window). A press in a sub-menu keeps the menus it came from open. With
/// `grab` presses in other apps close it too. Open popups with `grab`
/// right after a click or key press: Wayland refuses the grab otherwise. A
/// popup whose parent is a popup is a sub-menu; sub-menus of a grabbing
/// menu grab too. Drop popups before their parent, newest first.
///
/// On Wayland a popup opens only after its parent showed a frame: until
/// then [`Window::is_ready`] is false (do not draw; `rf_app::AppWindow`
/// waits by itself), and `Resized` comes when it opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Popup {
    pub parent: WindowId,
    /// Logical rectangle in the parent: x, y, width, height. The popup's
    /// top-left corner goes to the rectangle's bottom-left corner.
    pub anchor: (i32, i32, u32, u32),
    /// Take the keyboard and the pointer while open (menus).
    pub grab: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Other(u16),
}

/// The device of an [`Event::Pointer`]: a pointer that is not the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerKind {
    /// A pen on a tablet or on the screen.
    Pen,
    /// A finger on a touch screen.
    Touch,
}

/// What the pointer of an [`Event::Pointer`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerPhase {
    /// It moved: a finger while it is down, a pen also while it hovers.
    Moved,
    /// It touched, or a button (a pen's barrel button) went down.
    Down,
    /// It left the screen, or the button went up.
    Up,
    /// The system took it (a gesture of the system, a palm).
    Cancelled,
    /// It left the window (a pen out of range).
    Left,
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

impl Modifiers {
    /// The modifier of shortcuts on this OS: Command on macOS and iOS (a
    /// hardware keyboard of an iPad), Ctrl elsewhere. Use it for copy, paste, undo, save and friends, so they
    /// are Cmd+C on a Mac and Ctrl+C on Linux and Windows.
    pub fn command(&self) -> bool {
        if cfg!(target_vendor = "apple") { self.logo } else { self.ctrl }
    }
}

/// The stage of a touchpad gesture (a two-finger scroll, a pinch).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GesturePhase {
    Began,
    Changed,
    Ended,
    Cancelled,
}

/// What made an [`Event::Wheel`]. A UI glides to the place a notch asks
/// for, but follows a touchpad exactly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WheelSource {
    /// The window system does not say.
    #[default]
    Unknown,
    /// A mouse wheel with notches (also a tilted wheel).
    Wheel,
    /// A touchpad, or a wheel with fine steps (smooth or free-spinning
    /// wheels, a pointing stick). With fingers, [`Event::ScrollPhase`]
    /// may say when they touch and leave.
    Touchpad,
}

/// What the OS asks of the app as a whole, not of one window. See
/// [`Platform::set_app_handler`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppEvent {
    /// Open these URLs: files the user opened with the app (`file://`) and
    /// links with one of the app's own schemes. macOS sends this to the
    /// running app (`application:openURLs:`); elsewhere they come as
    /// program arguments.
    OpenUrls(Vec<String>),
    /// macOS: the Dock icon was clicked while the app runs. Show a window
    /// if none is open.
    Reopen,
}

/// A short feedback that the user feels: a tap of the device's haptic
/// engine (see [`Platform::haptic`]). The kinds are those of iOS
/// (`UIFeedbackGenerator`); other systems play what is closest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Haptic {
    /// The selection moved to another value: a picker turned, a slider
    /// went a step, a toggle switched.
    Selection,
    /// A light tap: something small snapped into place.
    Light,
    /// A medium tap.
    Medium,
    /// A heavy tap: something large landed.
    Heavy,
    /// A soft, damped tap.
    Soft,
    /// A hard, short tap.
    Rigid,
    /// A task worked.
    Success,
    /// A task needs attention.
    Warning,
    /// A task failed.
    Error,
}

/// A haptic to play now or at a set time ([`Platform::haptic`]). A
/// [`Haptic`] alone is one to play now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HapticInfo {
    pub haptic: Haptic,
    /// When to play it, on the app's clock (`rf_util::time::Instant`).
    /// `None`, or a time that has passed: now. For a sound and a haptic at
    /// the same moment, `rf_audio::Mixer::instant_of` gives the time of
    /// the sound's frame.
    pub at: Option<rf_util::time::Instant>,
}

impl From<Haptic> for HapticInfo {
    fn from(haptic: Haptic) -> HapticInfo {
        HapticInfo { haptic, at: None }
    }
}

/// What the system looks like: the user's settings that an app should
/// follow. See [`Platform::appearance`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Appearance {
    /// Dark mode.
    pub dark: bool,
    /// The accent colour (selection, focus rings, default buttons) as
    /// 0xAARRGGBB, not premultiplied. `None` when the system has none.
    pub accent: Option<u32>,
    /// The user asked for less animation.
    pub reduced_motion: bool,
    /// The user asked for more contrast.
    pub high_contrast: bool,
    /// The user asked for less transparency (macOS and iOS: Reduce
    /// Transparency; Windows: transparency effects off; the web:
    /// `prefers-reduced-transparency`). Linux and Android have no such
    /// setting: false there.
    pub reduced_transparency: bool,
    /// A click in a scroll bar's track jumps to the spot instead of paging
    /// (macOS: "Click in the scroll bar to: Jump to the spot"). Also on
    /// with `RF_SCROLLBAR_JUMP=1` on any system (`0` turns it off).
    pub scroll_jump: bool,
    /// The pointing devices, for CSS `@media (pointer)`, `(hover)`,
    /// `(any-pointer)` and `(any-hover)`. The web reads the page's own
    /// media queries; Windows and Wayland say whether a touch screen and
    /// a mouse are there; elsewhere a mouse.
    pub pointer: PointerDevices,
}

/// How exact a pointing device is: CSS `pointer` and `any-pointer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerAccuracy {
    None,
    /// A finger.
    Coarse,
    /// A mouse, a touchpad or a pen.
    Fine,
}

/// The pointing devices of the system: the main one (`pointer`, `hover`)
/// and all of them (`any_*`). The default is a mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerDevices {
    pub pointer: PointerAccuracy,
    /// The main pointer can hover.
    pub hover: bool,
    /// Some pointer is exact (a mouse, a touchpad, a pen).
    pub any_fine: bool,
    /// Some pointer is a finger (a touch screen).
    pub any_coarse: bool,
    /// Some pointer can hover.
    pub any_hover: bool,
}

impl PointerDevices {
    /// A mouse: what a desktop has.
    pub const MOUSE: PointerDevices = PointerDevices::from_devices(true, false);

    /// From what is there: a mouse (or a touchpad) is the main pointer
    /// when there is one, else a touch screen.
    pub const fn from_devices(mouse: bool, touch: bool) -> PointerDevices {
        let pointer = if mouse {
            PointerAccuracy::Fine
        } else if touch {
            PointerAccuracy::Coarse
        } else {
            PointerAccuracy::None
        };
        PointerDevices { pointer, hover: mouse, any_fine: mouse, any_coarse: touch, any_hover: mouse }
    }
}

impl Default for PointerDevices {
    fn default() -> PointerDevices {
        PointerDevices::MOUSE
    }
}

/// Layout-independent named keys plus characters for everything else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// The key's character on the current layout (lowercase for letters).
    Char(char),
    /// A key of the number pad that types this character while NumLock is
    /// on: a digit `0`..`9`, or the decimal key (`.`, or `,` on layouts
    /// that have a comma there). The typed character still arrives as
    /// [`Event::Text`]. With NumLock off these keys are `Home`, `End`, the
    /// arrows and so on. The other keys of the number pad (`+`, `-`, `*`,
    /// `/`, Enter) are the same as on the main block.
    Numpad(char),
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
    /// A pen or a finger on a touch screen, with an `id` that tells the
    /// fingers of a multi-touch apart (each keeps its id from `Down` to
    /// `Up`). The mouse comes as `PointerMoved`, `PointerButton` and
    /// `PointerLeft`. `button` is `Left` for a finger and a pen tip.
    /// Sent by the web (pointer events), Windows (`WM_POINTER`: fingers
    /// and pens), Wayland (`wl_touch`), X11 (XInput 2.2 touch events) and
    /// macOS (a tablet's pen).
    Pointer { window: WindowId, x: f32, y: f32, phase: PointerPhase, kind: PointerKind, id: u32, button: MouseButton, mods: Modifiers },
    /// Logical pixels; positive y scrolls content down (wheel towards the user).
    /// `source` tells a wheel with notches from a touchpad (see [`WheelSource`]).
    Wheel { window: WindowId, dx: f32, dy: f32, mods: Modifiers, source: WheelSource },
    Key { window: WindowId, key: Key, pressed: bool, repeat: bool, mods: Modifiers },
    /// Committed text (typed characters, compose results, IME commits).
    Text { window: WindowId, text: String },
    /// The input method's not yet committed text (pre-edit). Show it at
    /// the caret (renderfi makes it part of the field's text, as the web
    /// does). Each event replaces the one before; empty `text` means the
    /// pre-edit is gone (cancelled). `cursor` is a byte range in `text`
    /// (start, end) to show as caret or selection, `None` to show none.
    /// When the input method commits, `Text` comes and takes the place of
    /// the pre-edit. Only sent while [`Window::set_ime_allowed`] is on.
    ImePreedit { window: WindowId, text: String, cursor: Option<(usize, usize)> },
    /// The input method ends its pre-edit and keeps it as typed text
    /// (Android's `finishComposingText`). An app with no pre-edit shown
    /// ignores it.
    ImeFinish { window: WindowId },
    /// The system changed a field of the form it fills in
    /// ([`Window::set_autofill`]): a saved login, a code from a message, an
    /// address; on iOS and the web also what the user typed, because the
    /// system's own field has the keyboard there. `field` is the field's id
    /// (`FormField::id`), `text` its whole text now, `selection` the caret
    /// or the selection in it (byte offsets: start, end) when the system
    /// has one. Give it to the UI (`renderfi::Ui::autofill_input`; rf-app
    /// does it).
    Autofill { window: WindowId, field: u64, text: String, selection: Option<(usize, usize)> },
    /// The answer to [`Window::request_clipboard`]. `None` when the
    /// clipboard is empty, holds no text, or the other app did not answer.
    Clipboard { window: WindowId, text: Option<String> },
    /// The answer to [`Window::request_clipboard_data`]: the first wanted
    /// format that was offered, `None` when none was or the transfer failed.
    ClipboardData { window: WindowId, selection: Selection, data: Option<DataItem> },
    /// A drag from another app (or another of our windows) entered the
    /// window. `mimes` are the formats it offers. Answer with
    /// [`Window::accept_drop`]; until then a drop is refused.
    DragEnter { window: WindowId, x: f32, y: f32, mimes: Vec<String> },
    /// The drag moved over the window. Answer with `accept_drop` again when
    /// the place under the pointer takes other formats.
    DragMove { window: WindowId, x: f32, y: f32 },
    /// The drag left the window, or was cancelled.
    DragLeave { window: WindowId },
    /// The user dropped on the window and the data of the accepted format
    /// arrived (`None`: the source did not send it). No `DragLeave` follows.
    Drop { window: WindowId, x: f32, y: f32, action: DragAction, data: Option<DataItem> },
    /// A drag started with [`Window::start_drag`] is over. `action` is what
    /// the target did: after `Move` delete the data. `None`: cancelled, or
    /// dropped where nobody took it.
    DragEnded { window: WindowId, action: Option<DragAction> },
    /// A touchpad scroll started or ended (optional: macOS, and Wayland for
    /// the fingers; no momentum there).
    /// The scroll itself comes as [`Event::Wheel`]. With `momentum` the
    /// fingers are off the pad and the system keeps scrolling: stop a
    /// running momentum scroll when the user touches again (`Began` with
    /// `momentum: false`).
    ScrollPhase { window: WindowId, phase: GesturePhase, momentum: bool },
    /// A touchpad pinch at (x, y) (optional; macOS only for now). `delta`
    /// is the change in zoom since the last event: multiply your zoom by
    /// `1.0 + delta`.
    Pinch { window: WindowId, x: f32, y: f32, delta: f32, phase: GesturePhase },
    /// The mouse moved while the pointer is locked
    /// ([`Window::set_pointer_lock`]). `dx` and `dy` are how far, positive
    /// to the right and down. There is no position and no limit: the
    /// values keep coming when the cursor would be at the screen edge.
    ///
    /// The unit is the system's, and is not scaled by the window scale:
    ///
    /// - Wayland: the mouse's own counts, without pointer acceleration
    ///   (`dx_unaccel` of `zwp_relative_pointer_v1`).
    /// - X11: the mouse's own counts, without acceleration (XInput2 raw
    ///   motion). Without XInput2: logical pixels, with acceleration.
    /// - Windows: the mouse's own counts, without acceleration (raw
    ///   input). Device pixels for devices that report positions (a
    ///   tablet, a remote desktop).
    /// - macOS: points, with the system's acceleration (`NSEvent` deltas).
    ///
    /// A mouse sends about 400 to 1600 counts per inch of hand motion, so
    /// multiply by a sensitivity the user can set.
    PointerDelta { window: WindowId, dx: f32, dy: f32 },
    /// The pointer lock of the window changed without a call of
    /// [`Window::set_pointer_lock`]. `locked: false`: the system ended
    /// the lock (the window lost the focus, or the compositor took the
    /// pointer back): stop the tool that used it. `locked: true` comes on
    /// Wayland only, when the compositor has confirmed a lock: deltas
    /// come from then on. The other backends lock at once and send
    /// nothing for it.
    PointerLockChanged { window: WindowId, locked: bool },
    /// The display takes a new frame: draw now, for `time`. Comes once
    /// after [`Window::request_frame`] gave `None`. See [`FrameTime`].
    Frame { window: WindowId, time: FrameTime },
    /// A frame of the window is on the screen at `time` (the display's
    /// own report: Wayland with presentation-time; the time can be a
    /// little ahead). `frame` says which frame: the value that
    /// [`Window::frame_count`] had right after the frame was shown. For
    /// measuring; window systems that do not tell send nothing.
    Presented { window: WindowId, time: rf_util::time::Instant, frame: u64 },
    /// The window was shown or hidden, or the app as a whole was frozen,
    /// resumed, asked to quit, went on or off line, or is low on memory.
    /// `window` is [`WindowId::APP`] for the app-wide changes (see
    /// [`Lifecycle::is_window`]).
    Lifecycle { window: WindowId, change: Lifecycle },
}

/// What drives a window's frame events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameSource {
    /// The display or the compositor (Wayland frame callbacks, the X11
    /// Present extension, the swapchain's waitable object on Windows, a
    /// display link on macOS).
    Display,
    /// A timer at the display's refresh rate: the fallback.
    Timer,
    /// The virtual clock of the headless backend
    /// ([`Platform::set_virtual_clock`]). The value is the frame's time
    /// since the clock started.
    Virtual(std::time::Duration),
    /// Nothing: every request is answered at once and `present` is "now"
    /// (the headless backend without a virtual clock).
    Unpaced,
}

/// The time of a frame: when the picture that is drawn now will be on the
/// screen. Animations should show the state of that time, not of "now":
/// then they move by the same amount in every frame, at any refresh rate.
///
/// A window gets frame times from [`Window::request_frame`] (at once, when
/// no frame is on its way to the screen) or as [`Event::Frame`] (with the
/// display's next frame). Nothing is sent to a window that did not ask:
/// an idle app has no wake-ups.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameTime {
    /// When the frame will be on the screen (predicted).
    pub present: rf_util::time::Instant,
    /// The time between two frames of the display (1 / refresh rate).
    pub interval: std::time::Duration,
    /// The number of the display frame that `present` is. An app that
    /// draws every frame sees it grow by one; a step of `n` means `n - 1`
    /// display frames passed without a frame of the app.
    pub seq: u64,
    pub source: FrameSource,
}

impl FrameTime {
    /// A frame time for "now" that nothing paces.
    pub fn unpaced() -> FrameTime {
        FrameTime { present: rf_util::time::Instant::now(), interval: backend::frame_clock::DEFAULT_FRAME_INTERVAL, seq: 0, source: FrameSource::Unpaced }
    }
}

impl Event {
    /// The window the event is for.
    pub fn window(&self) -> WindowId {
        match self {
            Event::Resized { window, .. }
            | Event::CloseRequested { window }
            | Event::RedrawRequested { window }
            | Event::Focused { window, .. }
            | Event::PointerMoved { window, .. }
            | Event::PointerLeft { window }
            | Event::PointerButton { window, .. }
            | Event::Wheel { window, .. }
            | Event::Key { window, .. }
            | Event::Text { window, .. }
            | Event::ImePreedit { window, .. }
            | Event::ImeFinish { window }
            | Event::Autofill { window, .. }
            | Event::Clipboard { window, .. }
            | Event::ClipboardData { window, .. }
            | Event::DragEnter { window, .. }
            | Event::DragMove { window, .. }
            | Event::DragLeave { window }
            | Event::Drop { window, .. }
            | Event::DragEnded { window, .. }
            | Event::ScrollPhase { window, .. }
            | Event::Pinch { window, .. }
            | Event::Pointer { window, .. }
            | Event::PointerDelta { window, .. }
            | Event::PointerLockChanged { window, .. }
            | Event::Frame { window, .. }
            | Event::Presented { window, .. }
            | Event::Lifecycle { window, .. } => *window,
        }
    }
}

/// Drag and drop calls of a window, recorded by the headless backend. See
/// [`Window::drag_state`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DragState {
    /// The last [`Window::accept_drop`]: the format and the action, `None`
    /// when refused.
    pub accepted: Option<(String, DragAction)>,
    /// The last [`Window::start_drag`]: the data and the allowed actions.
    pub started: Option<(MimeData, Vec<DragAction>)>,
}

/// What a window asked of the input method. See [`Window::ime_state`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImeState {
    /// Set by [`Window::set_ime_allowed`].
    pub allowed: bool,
    /// Set by [`Window::set_ime_cursor_area`]: x, y, width, height.
    pub cursor_area: Option<(f32, f32, f32, f32)>,
    /// How many times [`Window::reset_ime`] was called.
    pub resets: u32,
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
    /// macOS: the window's content view (`NSView*`) and the `NSWindow*`.
    AppKit { ns_view: *mut std::ffi::c_void, ns_window: *mut std::ffi::c_void },
    /// iOS: the `UIView*` the app draws into.
    UiKit { ui_view: *mut std::ffi::c_void },
    /// Android: the activity's `ANativeWindow*`. When the app comes back
    /// from the background, Android gives a window again, often at the same
    /// address. `serial` counts the windows given: a new serial is a new
    /// surface, and the old swapchain must go first.
    AndroidNdk { a_native_window: *mut std::ffi::c_void, serial: u32 },
    /// The canvas of the page (the web backend). There is one per page,
    /// and the loader `renderfi.js` holds it: nothing to point at.
    Web,
    Headless,
}

/// Which backend is running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Wayland,
    X11,
    Windows,
    /// macOS (AppKit).
    Macos,
    /// iOS and iPadOS (UIKit).
    Ios,
    /// Android (the NDK's native activity).
    Android,
    /// A canvas in a browser (WebAssembly).
    Web,
    Headless,
}

/// The connection to the windowing system. Owned by one thread (the UI thread).
pub struct Platform {
    shared: Rc<RefCell<Shared>>,
}

/// The backend behind a [`Platform`] and the handles that
/// [`Window::platform`] gives.
struct Shared {
    backend: Box<dyn BackendImpl>,
    next_id: u64,
    /// `RF_PLATFORM_LOG`: how the loop spends its time (`backend::loop_log`).
    loop_log: backend::loop_log::LoopLog,
    /// Haptics that wait for their time, the first one first
    /// ([`Platform::haptic`] on a backend without its own timer).
    haptics_due: Vec<(rf_util::time::Instant, Haptic)>,
    /// The windows that want the device's tilt ([`Platform::want_device_tilt`]).
    tilt_wanted: Vec<WindowId>,
    /// What [`Platform::inject_locales`] pretends the system has, and how
    /// often it changed (headless only).
    locales: Option<SystemLocales>,
    locales_changes: u64,
}

/// A window. Dropping it closes the window.
pub struct Window {
    imp: Box<dyn WindowImpl>,
    /// The material asked for last (`set_material` does nothing for the same one).
    material_asked: Material,
    /// The hints given last (`set_text_input` does nothing for the same).
    text_input: TextInputHints,
    /// The form given last (`set_autofill` does nothing for the same).
    autofill: Option<rf_util::autofill::Form>,
    /// The window system the window belongs to ([`Window::platform`]).
    platform: Weak<RefCell<Shared>>,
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

/// Moves the headless backend's virtual clock from any thread. Get one
/// from [`Platform::display_ticker`].
#[derive(Clone)]
pub struct DisplayTicker {
    imp: Arc<dyn backend::TickImpl>,
}

impl DisplayTicker {
    /// The display's time moves on by `by` (as [`Platform::advance_clock`]
    /// does), and a blocked [`Platform::wait_events`] returns with the
    /// frame events that are due.
    pub fn tick(&self, by: std::time::Duration) {
        self.imp.tick(by);
    }
}

impl fmt::Debug for DisplayTicker {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("DisplayTicker")
    }
}

impl fmt::Debug for Waker {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Waker")
    }
}

/// [`Platform::set_prevent_quit`]: read by the backends inside the
/// system's quit request (one value per process, as there is one app).
static PREVENT_QUIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn quit_prevented() -> bool {
    PREVENT_QUIT.load(std::sync::atomic::Ordering::Relaxed)
}

/// True when `RF_PLATFORM_LOG` is set: crates on top of the platform
/// (rf-app) print their window activity with the backend's.
pub fn log_enabled() -> bool {
    backend::log_enabled()
}

/// Write a line for the developer to the system log, where it is seen
/// when the app's stderr is not: on iOS the unified log (the Console app,
/// `log stream`, `idevicesyslog`; `scripts/remote_ios.sh --code` reads
/// the pairing code there). Elsewhere it does nothing: stderr reaches the
/// developer there (rf-platform sends it to logcat on Android; on the web
/// the console is `web::log`).
pub fn system_log(text: &str) {
    backend::system_log(text);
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

/// Runs `main`, the app's code, on the window system of this machine.
/// Native desktop systems and the web just call it and give back what it
/// returns.
///
/// iOS must start UIKit first (`UIApplicationMain`, which never
/// returns): `launch` does that and runs `main` once the app's window
/// scene is there. The process then ends when `main` returns, with the
/// exit code that `main`'s value reports (as the value of Rust's `main`
/// does). So an iOS app should not end its loop. `rf_app::run` calls
/// `launch` itself; an app with a loop of its own wraps its main code:
///
/// ```ignore
/// fn main() -> Result<(), rf_platform::Error> {
///     rf_platform::launch(|| {
///         let mut platform = rf_platform::Platform::new()?;
///         // ... the app's loop ...
///         Ok(())
///     })
/// }
/// ```
///
/// A `launch` inside `launch` runs its code at once.
pub fn launch<R: std::process::Termination + 'static>(main: impl FnOnce() -> R + 'static) -> R {
    #[cfg(target_os = "ios")]
    {
        backend::launch_ios(Box::new(move || if main().report() == std::process::ExitCode::SUCCESS { 0 } else { 1 }))
    }
    #[cfg(not(target_os = "ios"))]
    {
        main()
    }
}

impl Platform {
    /// Connect to the best available backend (see module docs).
    pub fn new() -> Result<Platform, Error> {
        let _start = rf_trace::startup::span("platform (connect to the window system)");
        locale::watch();
        Ok(Platform::from_backend(backend::select()?))
    }
    /// A backend that creates invisible windows and only produces events you inject (tests).
    pub fn headless() -> Platform {
        Platform::from_backend(Box::new(backend::headless::HeadlessBackend::new()))
    }
    fn from_backend(backend: Box<dyn BackendImpl>) -> Platform {
        Platform { shared: Rc::new(RefCell::new(Shared { backend, next_id: 1, loop_log: Default::default(), haptics_due: Vec::new(), tilt_wanted: Vec::new(), locales: None, locales_changes: 0 })) }
    }
    /// The backend, for one call. A call from inside `wait_events` (an
    /// app handler) cannot have it: that is a bug of the caller.
    fn imp(&self) -> std::cell::RefMut<'_, Box<dyn BackendImpl>> {
        std::cell::RefMut::map(self.shared.borrow_mut(), |s| &mut s.backend)
    }
    pub fn backend(&self) -> Backend {
        self.imp().kind()
    }
    pub fn create_window(&mut self, desc: &WindowDesc) -> Result<Window, Error> {
        let _start = rf_trace::startup::span("window");
        let mut shared = self.shared.borrow_mut();
        let id = WindowId(shared.next_id);
        let imp = shared.backend.create_window(id, desc)?;
        shared.next_id += 1;
        drop(shared);
        let mut window = Window { imp, material_asked: desc.material, text_input: TextInputHints::default(), autofill: None, platform: Rc::downgrade(&self.shared) };
        if desc.fullscreen && desc.popup.is_none() {
            window.set_fullscreen(true);
        }
        Ok(window)
    }
    /// Wait up to `timeout` (None = forever) for events, then return all pending
    /// events. Returns immediately when events are already queued.
    ///
    /// Also returns (maybe with no events) after [`Waker::wake`].
    /// The headless backend never blocks forever: with `None` and nothing
    /// queued it returns at once, unless a [`Waker`] exists that could wake it.
    ///
    /// A haptic that waits for its time ([`HapticInfo::at`]) ends the wait
    /// then; it plays before this returns.
    pub fn wait_events(&mut self, timeout: Option<std::time::Duration>) -> Vec<Event> {
        // the wait and the system's event handlers: the profiler shows this
        // time as "wait" (and "loop.dispatch" inside it as input)
        rf_trace::zone!("loop.wait");
        let timeout = self.play_due_haptics(timeout);
        if !backend::log_enabled() {
            let events = self.imp().wait_events(timeout);
            self.play_due_haptics(None);
            return events;
        }
        let called = rf_util::time::Instant::now();
        let events = self.imp().wait_events(timeout);
        self.play_due_haptics(None);
        let line = self.shared.borrow_mut().loop_log.turn(called, rf_util::time::Instant::now(), events.len());
        if let Some(line) = line {
            backend::trace!("{line}");
        }
        events
    }
    /// Headless only: queue an event as if the system produced it.
    ///
    /// The headless backend also applies `Resized` to the window, so
    /// [`Window::size`] follows. It follows the rules of the pointer lock
    /// too: `PointerDelta` is dropped for a window that is not locked,
    /// `PointerMoved` for one that is, and `Focused { focused: false }` or
    /// `PointerLockChanged { locked: false }` ends the lock (the first
    /// adds the `PointerLockChanged` event). Real backends accept the
    /// call too and return the event from the next `wait_events`.
    pub fn inject(&mut self, event: Event) {
        self.imp().inject(event);
    }
    /// The user's languages and regional format now: [`system_locales`],
    /// or on the headless backend what [`Platform::inject_locales`] gave.
    pub fn system_locales(&self) -> SystemLocales {
        self.shared.borrow().locales.clone().unwrap_or_else(system_locales)
    }
    /// A number that changes when [`Platform::system_locales`] change.
    pub fn locales_serial(&self) -> u64 {
        locales_serial().wrapping_add(self.shared.borrow().locales_changes)
    }
    /// Headless only: the user changed the languages or the regional
    /// format of the system ([`Platform::system_locales`] gives them from
    /// now on; `None`: the real ones again). Every window gets a
    /// `RedrawRequested`, and [`Platform::locales_serial`] changes. Only
    /// this platform pretends: other platforms of the process (tests that
    /// run at the same time) keep theirs. Real backends ignore the call.
    pub fn inject_locales(&mut self, locales: Option<SystemLocales>) {
        if self.backend() == Backend::Headless {
            {
                let mut shared = self.shared.borrow_mut();
                shared.locales = locales;
                shared.locales_changes += 1;
            }
            let appearance = self.imp().appearance();
            // (the same redraw as for a change of the look)
            self.imp().inject_appearance(appearance);
        }
    }
    /// Headless only: the user changed the desktop settings. Real
    /// backends ignore the call.
    pub fn inject_appearance(&mut self, appearance: Appearance) {
        self.imp().inject_appearance(appearance);
    }
    /// Headless only: the pretend OS has these materials
    /// ([`Window::set_material`] gives the closest one, as a real window
    /// system does). Real backends ignore the call.
    pub fn inject_materials(&mut self, has: &[Material]) {
        self.imp().inject_materials(has);
    }
    /// Headless only: `window` is now on a screen with this stripe layout
    /// ([`Window::subpixel`]), as if the user moved it to another monitor.
    /// The window gets a `RedrawRequested`. Real backends ignore the call.
    pub fn inject_subpixel(&mut self, window: WindowId, subpixel: Subpixel) {
        self.imp().inject_subpixel(window, subpixel);
    }
    /// Headless only: `window` now has these safe area insets (top,
    /// right, bottom, left, in logical pixels; [`Window::safe_area`]), as
    /// on a phone with a notch. The window gets a `Resized` at its size,
    /// as on iOS and Android. Real backends ignore the call.
    pub fn inject_safe_area(&mut self, window: WindowId, insets: [f32; 4]) {
        self.imp().inject_safe_area(window, insets);
    }
    /// Headless only: the keyboard on the screen of a phone now covers
    /// `rect` of `window` (x, y, width, height in logical pixels;
    /// [`Window::keyboard_rect`]), or went away (`None`). `slide` is how it
    /// slid there: seconds and a cubic Bezier ([`Window::keyboard_slide`]).
    /// The window gets a `Resized` at its size, as on iOS. Real backends
    /// ignore the call.
    pub fn inject_keyboard(&mut self, window: WindowId, rect: Option<[f32; 4]>, slide: (f32, [f32; 4])) {
        self.imp().inject_keyboard(window, rect, slide);
    }
    /// Headless only: how many times [`Platform::wait_events`] returned
    /// because a [`Waker`] woke it. A test that runs an app's loop turns
    /// the loop only when the real one would: for an event, a timeout, or
    /// a wake (a worker's answer). Other backends give 0.
    pub fn wakes(&self) -> u64 {
        self.imp().wakes()
    }
    /// Headless only: the user drops `data` on `window` at (x, y). Queues
    /// `Event::Drop` with the item of the format the window accepted (see
    /// [`Window::accept_drop`]), or `DragLeave` when it refused. Real
    /// backends queue a `Drop` with the first item.
    pub fn inject_drop(&mut self, window: WindowId, x: f32, y: f32, data: &MimeData) {
        self.imp().inject_drop(window, x, y, data);
    }
    /// The system's look: dark mode, accent colour, reduced motion, high
    /// contrast. Cheap (the backend keeps it up to date). When the user
    /// changes a setting, every window gets a `RedrawRequested`: read it
    /// again when you draw. Backends that cannot tell give the default.
    ///
    /// `RF_COLOR_SCHEME=dark` or `light` overrides the system's dark mode
    /// (for trying a look).
    pub fn appearance(&self) -> Appearance {
        appearance::with_env(self.imp().appearance())
    }
    /// Tells the system which color scheme the app uses: `Some(true)`
    /// dark, `Some(false)` light, `None` the system's. Windows draws its
    /// common dialogs and menus in that scheme. At start they already
    /// follow the system (or `RF_COLOR_SCHEME`), so call this only to
    /// force a side. Other backends ignore it.
    pub fn set_preferred_dark(&self, dark: Option<bool>) {
        self.imp().set_preferred_dark(dark);
    }
    /// The headless platform: the calls of [`Platform::set_preferred_dark`]
    /// so far, oldest first (for tests). Other backends give none.
    pub fn preferred_dark_calls(&self) -> Vec<Option<bool>> {
        self.imp().preferred_dark_calls()
    }
    /// Plays a haptic on the device: iOS (`UIFeedbackGenerator`), macOS
    /// (a Force Touch trackpad: `NSHapticFeedbackManager`), Android
    /// (`performHapticFeedback`), the web (`navigator.vibrate`, where the
    /// browser has it). Give a [`Haptic`] to play it now, or a
    /// [`HapticInfo`] with a time to play it then (with a sound, for
    /// example). True when this system can play it (the user may still
    /// have turned haptics off); false on systems without haptics (Linux,
    /// Windows). Cheap.
    ///
    /// A haptic at a time plays from the timer closest to it:
    /// - Android: a timer of the system's UI thread (`Handler`), which is
    ///   not the thread that draws: within about 1 ms;
    /// - the web: `setTimeout`: within a few ms while the page is not busy;
    /// - iOS, macOS and the headless platform: the app's loop wakes for it
    ///   ([`Platform::wait_events`]): within about 1 ms while the loop
    ///   waits; a frame that is drawn at that time makes it late by the
    ///   rest of that frame's work (UIKit and AppKit play haptics only on
    ///   the main thread, which also draws).
    pub fn haptic(&self, info: impl Into<HapticInfo>) -> bool {
        let info = info.into();
        let now = rf_util::time::Instant::now();
        let Some(at) = info.at.filter(|at| *at > now) else { return self.imp().haptic(info.haptic) };
        if let Some(played) = self.imp().haptic_after(info.haptic, at.saturating_duration_since(now)) {
            return played;
        }
        if !self.imp().has_haptics() {
            return false;
        }
        let mut sh = self.shared.borrow_mut();
        let i = sh.haptics_due.partition_point(|(t, _)| *t <= at);
        sh.haptics_due.insert(i, (at, info.haptic));
        true
    }

    /// Plays the waiting haptics whose time came. Gives `timeout`, made
    /// shorter so that a wait ends at the next waiting haptic.
    fn play_due_haptics(&self, timeout: Option<std::time::Duration>) -> Option<std::time::Duration> {
        if self.shared.borrow().haptics_due.is_empty() {
            return timeout;
        }
        let now = rf_util::time::Instant::now();
        let due: Vec<Haptic> = {
            let mut sh = self.shared.borrow_mut();
            let n = sh.haptics_due.partition_point(|(at, _)| *at <= now);
            sh.haptics_due.drain(..n).map(|(_, h)| h).collect()
        };
        for h in due {
            self.imp().haptic(h);
        }
        let next = self.shared.borrow().haptics_due.first().map(|(at, _)| at.saturating_duration_since(now));
        match (timeout, next) {
            (Some(t), Some(n)) => Some(t.min(n)),
            (t, n) => t.or(n),
        }
    }

    /// Haptics that wait for their time ([`HapticInfo::at`]) and that the
    /// app's loop will play (the backend has no timer of its own for them).
    pub fn haptics_waiting(&self) -> usize {
        self.shared.borrow().haptics_due.len()
    }
    /// Gets `haptic` ready, so that the first [`Platform::haptic`] of its
    /// kind comes on time. iOS wakes the taptic engine for a few seconds
    /// (`UIFeedbackGenerator.prepare`); the generator is kept for later
    /// calls. Call it a moment before the haptic may play: when a picker
    /// opens, when a question shows. Cheap; calling it again does no
    /// harm. True when this system has something to get ready (iOS);
    /// false elsewhere, where there is nothing to do.
    pub fn prepare_haptic(&self, haptic: Haptic) -> bool {
        self.imp().prepare_haptic(haptic)
    }
    /// The headless platform: the calls of [`Platform::haptic`] so far,
    /// oldest first (for tests). Other backends give none.
    pub fn haptic_calls(&self) -> Vec<Haptic> {
        self.imp().haptic_calls()
    }
    /// Gives `handler` what the OS asks of the app as a whole
    /// ([`AppEvent`]). It is called on the UI thread, from inside
    /// `wait_events`; requests that came before (at launch) are given at
    /// once. Keep it short: hand the event to your own queue.
    /// `rf_app::wake_services` connects it to `rf-services`. Backends
    /// without such requests drop the handler.
    pub fn set_app_handler(&self, handler: impl Fn(AppEvent) + 'static) {
        self.imp().set_app_handler(Box::new(handler));
    }
    /// Headless only: frames follow a virtual clock from now on, with one
    /// display frame every `interval`. The clock starts at zero and only
    /// [`Platform::advance_clock`] moves it, so tests decide when the
    /// display's frames happen. Frame times have
    /// [`FrameSource::Virtual`]. Real backends ignore the call.
    pub fn set_virtual_clock(&mut self, interval: std::time::Duration) {
        self.imp().set_virtual_clock(interval);
    }
    /// Headless only: move the virtual clock forward by `by`. Windows that
    /// wait for a frame ([`Window::request_frame`]) get one
    /// [`Event::Frame`] when a display frame passed, however many passed.
    pub fn advance_clock(&mut self, by: std::time::Duration) {
        self.imp().advance_clock(by);
    }
    /// Headless only, with a virtual clock: `true` makes the display tell
    /// no frames, as a compositor that sends no frame callbacks (a hidden
    /// window, or one that is late). A window that waits for a frame then
    /// gets its [`Event::Frame`] from the frame clock itself, late (three
    /// display frames the first time, then twice as long each time, up to
    /// a quarter second), so a loop never stops. Real backends ignore the
    /// call.
    pub fn set_display_silent(&mut self, silent: bool) {
        self.imp().set_display_silent(silent);
    }
    /// The screens of the system, to check that a saved window place is
    /// still on one (a screen can be unplugged). The units are those of
    /// [`Window::position`]. Empty where the system does not tell or a
    /// client cannot place windows (Wayland, the web).
    pub fn monitors(&self) -> Vec<Monitor> {
        self.imp().monitors()
    }
    /// Headless only: the pretend system has these screens from now on
    /// ([`Platform::monitors`]). At first it has one of 1920x1080 at
    /// (0, 0), named `headless`.
    /// Real backends ignore the call.
    pub fn inject_monitors(&mut self, monitors: Vec<Monitor>) {
        self.imp().inject_monitors(monitors);
    }
    /// Run the device's motion sensor for `window` (`on`) or not: the
    /// sensor runs while at least one window wants it, and stops (it
    /// costs battery) when none does. rf-app's window wants it while its
    /// UI reads `env(device-tilt-*)` (`renderfi::Ui::device_tilt_wanted`)
    /// and the window is shown. Cheap: call it after each update; the
    /// system is told only of a change. Each reading wakes the loop; read
    /// it with [`Platform::device_tilt`].
    ///
    /// The sensors: iOS Core Motion (the device's attitude), Android the
    /// game rotation vector sensor, the web `DeviceOrientationEvent` (iOS
    /// Safari asks the user first: see `docs/platforms/web.md`). The
    /// desktops have none.
    pub fn want_device_tilt(&self, window: WindowId, on: bool) {
        let change = {
            let mut sh = self.shared.borrow_mut();
            let had = !sh.tilt_wanted.is_empty();
            match on {
                true if !sh.tilt_wanted.contains(&window) => sh.tilt_wanted.push(window),
                false => sh.tilt_wanted.retain(|w| *w != window),
                true => {}
            }
            let any = !sh.tilt_wanted.is_empty();
            (any != had).then_some(any)
        };
        if let Some(on) = change {
            backend::trace!("device tilt sensor {}", if on { "on" } else { "off" });
            self.imp().set_device_tilt(on);
        }
    }
    /// The last reading of the device's motion sensor: the tilt of the
    /// device around the screen's x axis and its y axis, in degrees, since
    /// the pose it had when the sensor started (each -90..90). `None`
    /// while the sensor does not run or gave nothing yet, and where there
    /// is none (the desktops). See [`Platform::want_device_tilt`].
    ///
    /// The axes are those of the screen as the UI is shown (they turn
    /// with the screen's orientation): x to the right, y up, and z out of
    /// the screen to the user. The angles turn by the right-hand rule: x
    /// grows when the top edge of the screen comes toward the user, y
    /// grows when the right edge goes away from the user.
    pub fn device_tilt(&self) -> Option<[f32; 2]> {
        self.imp().device_tilt()
    }
    /// True while the device's motion sensor runs.
    pub fn device_tilt_running(&self) -> bool {
        self.imp().device_tilt_running()
    }
    /// Headless only: the pretend device's sensor reads `tilt` from now on
    /// (`None`: it has no sensor). While the sensor runs
    /// ([`Platform::device_tilt_running`]), [`Platform::device_tilt`]
    /// gives it, and each new reading wakes the loop. At first the
    /// headless platform has no sensor. Real backends ignore the call.
    pub fn inject_device_tilt(&mut self, tilt: Option<[f32; 2]>) {
        self.imp().inject_device_tilt(tilt);
    }
    /// True when the network can be reached, as far as the system tells
    /// cheaply (Linux: a default route; macOS and Windows: not known, so
    /// true; the web: `navigator.onLine`). A change comes as
    /// [`Lifecycle::Online`] or [`Lifecycle::Offline`].
    pub fn online(&self) -> bool {
        self.imp().online()
    }
    /// The app has work that is not saved: when the system asks the app
    /// to quit ([`Lifecycle::QuitRequested`]), refuse where the system
    /// allows it (Windows: log off and shut down wait and show the reason;
    /// macOS: Cmd+Q and log out are cancelled; the web: the browser asks
    /// the user before the page goes, `beforeunload`). The app gets the
    /// event either way, asks the user or saves, and then quits by itself.
    /// Off at first. Linux has no such request without the session bus.
    pub fn set_prevent_quit(&self, prevent: bool) {
        PREVENT_QUIT.store(prevent, std::sync::atomic::Ordering::Relaxed);
        self.imp().set_prevent_quit(prevent);
    }
    /// What [`Platform::set_prevent_quit`] set last.
    pub fn prevent_quit(&self) -> bool {
        quit_prevented()
    }
    /// Headless only: the system asks the app to quit (a log out). Queues
    /// [`Lifecycle::QuitRequested`] and returns what the system would do:
    /// true when it quits, false when the app refused
    /// ([`Platform::set_prevent_quit`]). Real backends return true and
    /// queue nothing.
    pub fn inject_system_quit(&mut self) -> bool {
        let refuse = self.prevent_quit();
        if self.backend() != Backend::Headless {
            return true;
        }
        self.inject(Event::Lifecycle { window: WindowId::APP, change: Lifecycle::QuitRequested });
        !refuse
    }
    /// A handle that other threads can use to wake `wait_events`.
    pub fn waker(&self) -> Waker {
        Waker { imp: self.imp().waker() }
    }
    /// Headless only: a handle that moves the virtual clock
    /// ([`Platform::set_virtual_clock`]) from another thread, like a real
    /// display that takes its frames while the loop sleeps. Each
    /// [`DisplayTicker::tick`] ends a blocked [`Platform::wait_events`],
    /// which then gives the frame events that are due, with no input
    /// event. Tests use it to check that frames follow the display, not
    /// the mouse. `None` on real backends.
    pub fn display_ticker(&self) -> Option<DisplayTicker> {
        self.imp().display_ticker().map(|imp| DisplayTicker { imp })
    }
}

impl Drop for Window {
    /// A window that goes wants the device's tilt no more
    /// ([`Platform::want_device_tilt`]): the sensor stops with the last one.
    fn drop(&mut self) {
        let Some(shared) = self.platform.upgrade() else { return };
        let id = self.imp.id();
        let Ok(mut sh) = shared.try_borrow_mut() else { return };
        if sh.tilt_wanted.contains(&id) {
            sh.tilt_wanted.retain(|w| *w != id);
            if sh.tilt_wanted.is_empty() {
                sh.backend.set_device_tilt(false);
            }
        }
    }
}

impl Window {
    /// Another handle to the window system this window belongs to, for
    /// code that has the window but not the [`Platform`] (rf-app's
    /// add-ins open windows of their own through it, and give the app
    /// input as events). `None` once the platform is dropped. Do not call
    /// it from inside [`Platform::wait_events`] (an app handler).
    pub fn platform(&self) -> Option<Platform> {
        self.platform.upgrade().map(|shared| Platform { shared })
    }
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
    /// The safe area insets: how far a notch, round corners or a home bar
    /// cover the window from its top, right, bottom and left edge, in
    /// logical pixels (CSS `env(safe-area-inset-top)` ...). The web
    /// backend reads the browser's own `env()` values; a desktop window
    /// has none (all 0). A `Resized` event comes when they change.
    pub fn safe_area(&self) -> [f32; 4] {
        self.imp.safe_area()
    }
    /// The part of the window that the keyboard on the screen covers: x,
    /// y, width and height in logical pixels (the web's
    /// `navigator.virtualKeyboard.boundingRect`, CSS
    /// `env(keyboard-inset-*)`). `None` while no such keyboard is shown,
    /// and on systems without one. A `Resized` event comes when it
    /// changes. iOS reports it.
    pub fn keyboard_rect(&self) -> Option<[f32; 4]> {
        self.imp.keyboard_rect()
    }
    /// How the keyboard slid to its last `keyboard_rect` (or away): the
    /// time in seconds and the curve as a cubic Bezier (x1, y1, x2, y2),
    /// as the system tells it (iOS: the keyboard notification; Android:
    /// the insets animation; the web: [`KEYBOARD_SLIDE_WEB`] seconds of
    /// ease-out). 0 seconds: it jumped. rf-app gives it to the UI
    /// (`CssEnv::keyboard_slide`), so that the focused field scrolls above
    /// the keyboard as it slides.
    pub fn keyboard_slide(&self) -> (f32, [f32; 4]) {
        self.imp.keyboard_slide()
    }
    /// The stripe layout of the screen the window is on: `RF_SUBPIXEL` when
    /// set, else what the window system reports (Wayland: `wl_output`
    /// geometry; X11: `Xft.rgba`; Windows: the ClearType settings). It can
    /// change when the window moves to
    /// another screen, so ask again when drawing.
    pub fn subpixel(&self) -> Subpixel {
        static FORCED: std::sync::OnceLock<Option<Subpixel>> = std::sync::OnceLock::new();
        FORCED.get_or_init(|| rf_util::env::parsed("RF_SUBPIXEL", Subpixel::parse)).unwrap_or_else(|| self.imp.subpixel())
    }
    /// The buffer size to present right now: [`physical_size`] of the
    /// logical size, or the exact size in device pixels where the window
    /// system counts in those (Windows: a window can be 1001 pixels wide
    /// at scale 1.5, which is no whole logical size). On Windows it is
    /// (0, 0) while the window is minimized: draw nothing then
    /// (`rf_app::Renderer::draw` skips such a frame).
    pub fn physical_size(&self) -> (u32, u32) {
        self.imp.physical_size()
    }
    /// Where the window is on the screen now, to open a window at the same
    /// place later ([`WindowDesc::position`]). The units are the window
    /// system's: X11 and Windows count device pixels from the top-left of
    /// the screen (X11 the content's corner, Windows the frame's), macOS
    /// points from the bottom-left (the frame's corner). `None` on Wayland,
    /// where a client cannot know where its window is.
    pub fn position(&self) -> Option<(i32, i32)> {
        self.imp.position()
    }
    pub fn set_title(&mut self, title: &str) {
        self.imp.set_title(title);
    }
    /// True when the window shows what is behind it where its pixels are
    /// not opaque: [`WindowDesc::transparent`] was asked for and the window
    /// system can do it. X11 cannot without a compositing manager or a
    /// 32 bit visual. A renderer then clears to transparent and gives
    /// premultiplied alpha.
    pub fn is_transparent(&self) -> bool {
        self.imp.transparent()
    }
    /// Ask the OS to draw `material` behind the window's transparent parts
    /// (the desktop, blurred and tinted). Each system gives the closest it
    /// has, or none: ask [`Window::material`] afterwards.
    ///
    /// - Wayland: every material is the compositor's blur, through
    ///   `ext-background-effect-v1` or KDE's `org_kde_kwin_blur`. A
    ///   compositor with neither gives none.
    /// - Windows 11 (22H2 or newer): `Mica` and `Acrylic` are the system
    ///   backdrops; `Blur` and `Vibrancy` give acrylic. Older Windows: none.
    /// - macOS: `Blur` and `Vibrancy` are a visual effect view behind the
    ///   content; `Mica` and `Acrylic` give the same view.
    /// - X11 and headless: none.
    ///
    /// A window that is not transparent shows no material.
    pub fn set_material(&mut self, material: Material) {
        if material != self.material_asked {
            self.material_asked = material;
            self.imp.set_material(material);
        }
    }
    /// The material the window shows now: what the OS gave for the last
    /// [`Window::set_material`] (or [`WindowDesc::material`]).
    /// `Material::None` when it has none. An app without one can still
    /// blur its own content (CSS `backdrop-filter`), but no app can blur
    /// what is behind its window without the OS.
    pub fn material(&self) -> Material {
        self.imp.material()
    }
    /// Ask for a new logical size. A `Resized` event comes when the window
    /// system agrees (a tiling window manager may not; a fullscreen window
    /// keeps the screen's size).
    pub fn set_size(&mut self, width: u32, height: u32) {
        self.imp.set_size(width.max(1), height.max(1));
    }
    /// The smallest logical size the user can make the window (`None`: no
    /// limit). A window that is not resizable keeps its size anyway.
    pub fn set_min_size(&mut self, size: Option<(u32, u32)>) {
        self.imp.set_min_size(size.map(|(w, h)| (w.max(1), h.max(1))));
    }
    /// Move the window to a place in the units of [`Window::position`].
    /// Wayland does not let a client place its windows: there it does
    /// nothing.
    pub fn set_position(&mut self, x: i32, y: i32) {
        self.imp.set_position(x, y);
    }
    /// Show or hide the window. A hidden window gets no input. Wayland
    /// cannot hide a window: there hiding minimizes it, and showing it
    /// again is up to the user.
    pub fn set_visible(&mut self, visible: bool) {
        self.imp.set_visible(visible);
    }
    /// False after `set_visible(false)`.
    pub fn is_visible(&self) -> bool {
        self.imp.is_visible()
    }
    /// Bring the window to the front and give it the keyboard. Window
    /// systems may refuse when the app is not active (Wayland always
    /// does: the user decides there); a `Focused` event says what happened.
    pub fn focus(&mut self) {
        self.imp.focus();
    }
    /// Fill the screen without a frame, or go back. A `Resized` event
    /// follows.
    pub fn set_fullscreen(&mut self, fullscreen: bool) {
        self.imp.set_fullscreen(fullscreen);
    }
    /// True while the window fills the screen (asked for or done by the
    /// user, when the window system tells).
    pub fn is_fullscreen(&self) -> bool {
        self.imp.is_fullscreen()
    }
    /// Make the window as large as the screen allows, with its frame, or
    /// go back to its normal size. A `Resized` event follows. The web
    /// ignores it.
    pub fn set_maximized(&mut self, maximized: bool) {
        self.imp.set_maximized(maximized);
    }
    /// True while the window is maximized (asked for or done by the user,
    /// when the window system tells).
    pub fn is_maximized(&self) -> bool {
        self.imp.is_maximized()
    }
    /// Where the window's top left corner is on the screen, in device
    /// pixels: X11 only (a round trip to the server). Wayland does not
    /// tell a window where it is, and the headless backend has no screen:
    /// both give `None`. Screen readers use it (rf-access).
    pub fn screen_position(&self) -> Option<(i32, i32)> {
        self.imp.screen_position()
    }
    pub fn set_cursor(&mut self, cursor: CursorIcon) {
        self.imp.set_cursor(cursor);
    }
    /// Locks the pointer to the window (`true`) or frees it (`false`).
    /// For a camera that looks around with the mouse, and for drags that
    /// must not stop at the screen edge.
    ///
    /// While locked, the cursor is hidden and stays in its place, no
    /// [`Event::PointerMoved`] comes, and every move of the mouse comes as
    /// [`Event::PointerDelta`]. Buttons, the wheel and keys work as
    /// before. Unlocking shows the cursor again where it was when the
    /// lock started.
    ///
    /// Returns true when the pointer is locked now, or will be: Wayland
    /// locks when the compositor agrees (at once when the window has the
    /// focus and the pointer is over it; [`Event::PointerLockChanged`]
    /// with `locked: true` says when). False when the system cannot lock
    /// (no such protocol, the window is not the active one on Windows and
    /// macOS, a failed grab on X11). Unlocking always returns false.
    ///
    /// The lock ends by itself when the window loses the focus or the
    /// system takes the pointer back; the window then gets
    /// `PointerLockChanged { locked: false }`. Lock again after the next
    /// click or key press if the tool should go on. Call it from a click
    /// or a key press in the window.
    pub fn set_pointer_lock(&mut self, lock: bool) -> bool {
        self.imp.set_pointer_lock(lock)
    }
    /// True from a [`Window::set_pointer_lock`] that returned true until
    /// the app or the system ends the lock.
    pub fn pointer_locked(&self) -> bool {
        self.imp.pointer_locked()
    }
    /// Ask for a `RedrawRequested` event (coalesced; at most one per frame).
    pub fn request_redraw(&mut self) {
        self.imp.request_redraw();
    }
    /// Ask to draw a frame. `Some`: draw now, for that time (no frame of
    /// this window is on its way to the screen, so nothing is gained by
    /// waiting). `None`: the display is still busy with the last frame;
    /// one [`Event::Frame`] comes when it takes the next one. Asking again
    /// before that changes nothing. A frame that was asked for need not be
    /// drawn. When the display does not tell its next frame in time (a
    /// lost frame callback, a hidden window), the event still comes: three
    /// display frames late the first time, then later each time, up to a
    /// quarter second late. A loop that sleeps in `wait_events` is woken
    /// for it.
    ///
    /// This is the frame clock: an app that draws only on these answers
    /// draws at the display's refresh rate (60 to 240 Hz and more), and an
    /// app that asks for nothing is never woken. `RF_FRAME_CLOCK=timer`
    /// makes every backend use a plain timer at the refresh rate instead of
    /// the display's own events (for finding problems with those).
    pub fn request_frame(&mut self) -> Option<FrameTime> {
        self.imp.request_frame()
    }
    /// Call right before a GPU frame is shown on [`Window::raw_handle`]
    /// (`rf_app::Renderer` does): the window asks the display to report
    /// that frame (Wayland: the frame callback and the presentation time
    /// go with the swapchain's commit). `width x height` is the size of
    /// the frame's image in device pixels (the swapchain's size).
    ///
    /// On Wayland this also says how the compositor shows the image. A
    /// frame at the window's size now ([`Window::physical_size`]) answers
    /// the last configure, and the viewport shows it at the window's
    /// logical size. A frame of another size (drawn before the window
    /// changed) is shown at its own size and answers nothing: the
    /// compositor never stretches it to the new size.
    /// [`Window::present`] does this by itself.
    pub fn will_present(&mut self, width: u32, height: u32) {
        self.imp.will_present(width, height);
    }
    /// The number of frames the window was told about so far
    /// ([`Window::will_present`], [`Window::present`]), on window systems
    /// that report shown frames ([`Event::Presented`] names a frame by
    /// this number); 0 elsewhere.
    pub fn frame_count(&self) -> u64 {
        self.imp.frame_count()
    }
    /// The time between two frames of the display the window is on, as
    /// far as known (else 1/60 s).
    pub fn frame_interval(&self) -> std::time::Duration {
        self.imp.frame_interval()
    }
    /// Windows: a handle that is signaled when the display can take the
    /// next frame of this window: the frame latency waitable object of
    /// its swapchain (`rf_app::Renderer` gives it). The frame clock then
    /// waits for it instead of a timer. `None`: no such handle any more.
    /// Other backends ignore the call.
    pub fn set_frame_waitable(&mut self, handle: Option<*mut std::ffi::c_void>) {
        self.imp.set_frame_waitable(handle);
    }
    /// Show a frame. `pixels`: premultiplied 0xAARRGGBB rows (`stride` in
    /// pixels), physical size `width x height`, normally `ceil(logical * scale)`.
    /// Copies the pixels; returns immediately.
    pub fn present(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32) -> Result<(), Error> {
        check_frame(pixels, width, height, stride)?;
        self.imp.present(pixels, width, height, stride)
    }
    /// Show a frame of which only parts changed. `pixels` is the whole
    /// frame, as for [`Window::present`]. `damage` lists the boxes where
    /// it differs from the frame of this window's last `present` or
    /// `present_damaged` call. The backend then copies only those boxes
    /// and tells the window system that only they changed (Wayland:
    /// `wl_surface.damage_buffer`; X11 and Windows: one copy per box).
    ///
    /// The window shows all of `pixels` afterwards in every case. A
    /// backend copies everything when it has to: the first frame, a new
    /// size, a window that was covered and uncovered, or a backend that
    /// keeps nothing (macOS for now). So a caller may always give the
    /// true damage, and an empty list when nothing changed.
    pub fn present_damaged(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32, damage: &[DamageRect]) -> Result<(), Error> {
        check_frame(pixels, width, height, stride)?;
        self.imp.present_damaged(pixels, width, height, stride, damage)
    }
    pub fn raw_handle(&self) -> RawHandle {
        self.imp.raw_handle()
    }
    /// False while the window cannot show frames yet: on Wayland a popup
    /// waits until its parent showed its first frame. Do not draw until
    /// then (`present` drops frames meanwhile); a `Resized` event comes
    /// when it is ready. True on other backends.
    pub fn is_ready(&self) -> bool {
        self.imp.ready()
    }
    /// Tells the window that a frame was shown without [`Window::present`]
    /// (a GPU swapchain on [`Window::raw_handle`]). Call it after the GPU
    /// presents (`rf_app::Renderer` does): the frame clock then waits for
    /// the display before the next frame, and popups of this window that
    /// wait for its first frame open. Cheap.
    pub fn frame_presented(&mut self) {
        self.imp.presented(rf_util::time::Instant::now());
    }
    /// [`Window::frame_presented`] for a present that returned at `at`
    /// (on a render thread: the UI thread hears of it later). The frame
    /// clock learns from the true time how late a frame can start.
    pub fn frame_presented_at(&mut self, at: rf_util::time::Instant) {
        self.imp.presented(at);
    }
    /// The window's name for other processes, in the form the
    /// xdg-desktop-portal takes as a parent window: `wayland:<handle>`
    /// (the toplevel is exported with xdg-foreign, `zxdg_exporter_v2`, at
    /// the first call, which waits for the compositor once; then it is
    /// cached; a popup gives its toplevel's) or `x11:<hex window id>`.
    /// `None` when there is none (other backends, or a compositor without
    /// xdg-foreign). `rf_app::parent_window` uses it for file dialogs.
    pub fn export_handle(&self) -> Option<String> {
        self.imp.export_handle()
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
        self.imp.set_selection(Selection::Clipboard, MimeData::from_text(text));
    }
    /// Asks for the clipboard text. The answer comes later from
    /// [`Platform::wait_events`] as [`Event::Clipboard`] for this window.
    /// Each call gets exactly one answer.
    pub fn request_clipboard(&mut self) {
        self.imp.request_selection(Selection::Clipboard, Want::Text);
    }
    /// Puts `data` on a clipboard, in all its formats. Other apps pick the
    /// format they like best; text is also offered under the old text
    /// names. The same Wayland rule as for [`Window::set_clipboard`]
    /// applies (the primary selection may also be set after a drag
    /// selection).
    pub fn set_clipboard_data(&mut self, selection: Selection, data: MimeData) {
        self.imp.set_selection(selection, data);
    }
    /// Asks for clipboard data in the first of `mimes` that the clipboard
    /// offers ([`mime::TEXT`] finds any text and gives UTF-8). The answer
    /// comes later as [`Event::ClipboardData`]; each call gets exactly one.
    pub fn request_clipboard_data(&mut self, selection: Selection, mimes: &[&str]) {
        self.imp.request_selection(selection, Want::Mimes(mimes.iter().map(|m| m.to_string()).collect()));
    }
    /// Answers a [`Event::DragEnter`] or [`Event::DragMove`]: take the drop
    /// in format `mime` (one of the offered ones) with `action`, or refuse
    /// it (`None`). When the source does not allow `Move`, it is a copy.
    /// Cheap to call on every move: nothing is sent when nothing changed.
    pub fn accept_drop(&mut self, mime: Option<&str>, action: DragAction) {
        self.imp.accept_drop(mime, action);
    }
    /// Starts dragging `data` out of the window while a mouse button is
    /// held (call it from a pointer move). `actions` are what the target
    /// may do (`Copy` when empty). `icon` is shown under the pointer. The
    /// window gets no pointer events until [`Event::DragEnded`]; tell the
    /// UI that its pointer is gone (`renderfi::Input::PointerCancel`).
    pub fn start_drag(&mut self, data: MimeData, actions: &[DragAction], icon: Option<&DragIcon>) {
        let actions = if actions.is_empty() { &[DragAction::Copy][..] } else { actions };
        self.imp.start_drag(data, actions, icon);
    }
    /// Headless only: the drag and drop calls of this window. `None` on
    /// real backends.
    pub fn drag_state(&self) -> Option<DragState> {
        self.imp.drag_state()
    }
    /// Turns the input method on or off for this window. Turn it on while
    /// a text field has focus, off otherwise (then keys are plain keys,
    /// which shortcuts and games want). Off at first.
    pub fn set_ime_allowed(&mut self, allowed: bool) {
        self.imp.set_ime_allowed(allowed);
    }
    /// The app ended the input method's composition itself and kept its
    /// text (the field lost the focus, the caret moved, the app set
    /// another text: `renderfi::Ui::take_ime_reset` says so). The input
    /// method drops its own composition and starts again, so it does not
    /// commit the same text a second time. Android restarts the input,
    /// iOS and macOS unmark the marked text, Windows cancels the
    /// composition, Wayland and X11 reset the input context.
    pub fn reset_ime(&mut self) {
        self.imp.reset_ime();
    }
    /// What the keyboard on the screen should be like for the field that
    /// has the focus: its kind, the label of the Enter key, capitals,
    /// corrections, a password, autofill (see [`TextInputHints`];
    /// `renderfi::Ui::text_input_hints` makes it from the field's HTML
    /// attributes). Give it before [`Window::set_ime_allowed`] turns the
    /// input method on; a change while it is on applies at once. iOS uses
    /// all of it; systems without a keyboard on the screen ignore it.
    /// Giving the same hints again costs nothing.
    pub fn set_text_input(&mut self, hints: &TextInputHints) {
        if self.text_input != *hints {
            self.text_input = hints.clone();
            self.imp.set_text_input(hints);
        }
    }
    /// Does the system fill in forms on this backend? True on iOS, Android
    /// and the web (and on the headless backend, which records the steps). An
    /// app loop makes the form only then (`renderfi::Ui::autofill_form`).
    pub fn takes_autofill(&self) -> bool {
        self.imp.takes_autofill()
    }
    /// The form the system may fill in now: the fields with an
    /// `autocomplete` field name around the focused field, with their
    /// boxes and texts (`renderfi::Ui::autofill_form` makes it; rf-app
    /// gives it after each frame). iOS keeps a hidden text field of its own
    /// for each field, so it offers saved logins and codes above the
    /// keyboard and offers to save a new login when a sent form goes away
    /// (`FormState::finished`). Android gets the fields as the virtual
    /// children of its view. The web keeps a hidden `<input>` per field in
    /// a hidden `<form>` of the page, which it submits when a sent form
    /// goes away. What the system puts into a field comes back
    /// as [`Event::Autofill`]. See [`autofill`]. Giving the same form again
    /// costs a comparison; backends without autofill ignore the call.
    pub fn set_autofill(&mut self, state: &rf_util::autofill::FormState) {
        if state.finished.is_none() && self.autofill == state.form {
            return;
        }
        self.autofill.clone_from(&state.form);
        self.imp.set_autofill(state);
    }
    /// Headless only: every step [`Window::set_autofill`] asked of the
    /// system so far. `None` on real backends.
    pub fn autofill_log(&self) -> Option<Vec<autofill::Op>> {
        self.imp.autofill_log()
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
/// A box of a frame in device pixels (see [`Window::present_damaged`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DamageRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl DamageRect {
    /// The part of the box inside a frame of `width x height`. `None`
    /// when nothing of it is inside.
    pub fn inside(&self, width: u32, height: u32) -> Option<DamageRect> {
        let (x1, y1) = (self.x.saturating_add(self.width).min(width), self.y.saturating_add(self.height).min(height));
        (self.x < x1 && self.y < y1).then(|| DamageRect { x: self.x, y: self.y, width: x1 - self.x, height: y1 - self.y })
    }
}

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
    fn damage_boxes_are_cut_to_the_frame() {
        let r = DamageRect { x: 10, y: 20, width: 100, height: 50 };
        assert_eq!(r.inside(200, 200), Some(r));
        assert_eq!(r.inside(60, 30), Some(DamageRect { x: 10, y: 20, width: 50, height: 10 }));
        assert_eq!(r.inside(10, 200), None);
        assert_eq!(DamageRect { x: 5, y: 5, width: u32::MAX, height: 1 }.inside(8, 8), Some(DamageRect { x: 5, y: 5, width: 3, height: 1 }));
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
