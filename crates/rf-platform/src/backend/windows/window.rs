//! One window: creation, the window procedure, size and DPI, focus, the
//! cursor, popups and the CPU present path.
//!
//! Mouse and keyboard messages are in `input.rs`, IME messages in `ime.rs`,
//! drag and drop in `dnd.rs`.
//!
//! # Who owns what
//!
//! [`WindowState`] is shared (`Rc`) by three owners:
//!
//! - the app's `Window` ([`WindowsWindow`]); dropping it destroys the
//!   Win32 window;
//! - the Win32 window itself: a pointer in `GWLP_USERDATA`, set after
//!   creation and given back at `WM_NCDESTROY` (the last message);
//! - each running call of the window procedure, so the state stays alive
//!   when the window is destroyed in the middle of a message.
//!
//! # Popups
//!
//! A popup ([`crate::Popup`]: a menu, a tooltip) is a window without a
//! frame that is owned by its parent window (so it stays above it) and
//! never becomes the active window: the parent's title bar stays active
//! and the parent keeps the keyboard focus. For a popup with `grab`:
//!
//! - key and text events of the focused window are sent under the
//!   popup's id (`Shared::key_target`), so the menu gets the keys;
//! - a mouse press closes it (`CloseRequested`, once) by the rule all
//!   backends share (`backend/popup.rs`): a press closes every popup
//!   except the pressed one and its parents. A press on a title bar or
//!   in another program (which we see as the app losing the activation)
//!   closes them all.
//!
//! Input methods stay with the focused window: a text field inside a
//! popup gets typed characters, but no pre-edit.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use rf_util::time::Instant;
use std::time::Duration;

use super::dnd::{DragOut, DropState};
use super::ffi::*;
use super::ime::ImeData;
use super::input::InputState;
use super::settings::{self, MonitorInfo};
use super::{Shared, clipboard, last_error};
use crate::backend::clipboard::Want;
use crate::backend::frame_clock::DisplayClock;
use crate::backend::pacer::{FramePacer, Pace};
use crate::backend::popup::place_popup;
use crate::backend::win_pointer::{WM_POINTERCAPTURECHANGED, WM_POINTERDOWN, WM_POINTERLEAVE, WM_POINTERUP, WM_POINTERUPDATE};
use crate::backend::{WindowImpl, trace};
use crate::utf16::to_wide;
use crate::{CursorIcon, DamageRect, DragAction, DragIcon, Error, Event, FrameSource, FrameTime, MimeData, Popup, RawHandle, Selection, Subpixel, WindowDesc, WindowId, logical_size, physical_size};

/// The window class of all our windows.
pub const CLASS_NAME: &str = "renderfi.window";

/// What makes a popup different from a normal window.
struct PopupState {
    /// The window the popup belongs to.
    parent: WindowId,
    /// Takes the keyboard, and closes on a press elsewhere.
    grab: bool,
    /// `CloseRequested` was sent: once is enough.
    close_sent: Cell<bool>,
}

pub struct WindowState {
    pub(super) shared: Rc<Shared>,
    id: WindowId,
    /// 0 once the Win32 window is destroyed.
    hwnd: Cell<HWND>,
    /// Size of the client area in device pixels (at least 1x1).
    pub(super) client: Cell<(u32, u32)>,
    /// The window is minimized (it keeps its `client` size for later).
    minimized: Cell<bool>,
    /// Windows asked for the window to be drawn (`WM_PAINT`: it was
    /// uncovered or is new): the next frame is copied whole.
    lost_pixels: Cell<bool>,
    /// The size of the last frame the window got.
    shown: Cell<Option<(u32, u32)>>,
    /// Device pixels per logical pixel: the window's DPI / 96.
    scale: Cell<f32>,
    /// The client size and scale of the last `Resized` event, so the app
    /// gets one event per change.
    reported: Cell<(u32, u32, f32)>,
    pacer: Cell<FramePacer>,
    /// The frame clock (`Window::request_frame`).
    clock: Cell<DisplayClock>,
    /// The frame latency waitable object of the window's swapchain
    /// (`Window::set_frame_waitable`), or 0: then a timer in step with
    /// the desktop compositor drives the clock.
    waitable: Cell<HANDLE>,
    monitor: Cell<MonitorInfo>,
    /// The cursor shown over the client area.
    pub(super) cursor: Cell<HCURSOR>,
    /// `Some` for a popup.
    popup: Option<PopupState>,
    pub(super) input: InputState,
    pub(super) ime: ImeData,
    pub(super) drop: DropState,
    /// The window style (`WS_*`) and extended style it was made with.
    style: u32,
    ex_style: u32,
    /// The smallest logical client size (`WM_GETMINMAXINFO`).
    min_size: Cell<Option<(u32, u32)>>,
    /// `WindowDesc::transparent`: made with `WS_EX_NOREDIRECTIONBITMAP`.
    transparent: bool,
    /// The system backdrop the window shows (`settings::set_backdrop`).
    material: Cell<crate::Material>,
    visible: Cell<bool>,
    /// While fullscreen: the window rectangle to go back to.
    windowed: Cell<Option<RECT>>,
}

impl WindowState {
    pub fn id(&self) -> WindowId {
        self.id
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd.get()
    }

    pub fn scale(&self) -> f32 {
        self.scale.get()
    }

    pub(super) fn push(&self, event: Event) {
        self.shared.push(event);
    }

    /// See `Shared::push_pointer`.
    pub(super) fn push_pointer(&self, event: Event) {
        self.shared.push_pointer(event);
    }

    /// Changes the redraw state (a `Copy` value in a `Cell`).
    fn update_pacer<R>(&self, f: impl FnOnce(&mut FramePacer) -> R) -> R {
        let mut pacer = self.pacer.get();
        let result = f(&mut pacer);
        self.pacer.set(pacer);
        result
    }

    pub fn request_redraw(&self) {
        self.update_pacer(FramePacer::request);
    }

    /// See `Shared::collect_redraws`.
    pub fn poll_redraw(&self, now: Instant) -> Pace {
        let interval = self.monitor.get().frame_interval;
        self.update_pacer(|pacer| pacer.poll(now, interval))
    }

    /// Changes the frame clock (a `Copy` value in a `Cell`).
    fn update_clock<R>(&self, f: impl FnOnce(&mut DisplayClock) -> R) -> R {
        let mut clock = self.clock.get();
        let result = f(&mut clock);
        self.clock.set(clock);
        result
    }

    /// Brings the clock in step with the display before it is asked.
    ///
    /// What drives it: the swapchain's waitable object when the window has
    /// one, else a timer. Inside one of Windows' own message loops (a
    /// window is moved, a menu is open) only timers reach us, so there it
    /// is always the timer. The timer's frames are the desktop
    /// compositor's frames when it tells them (and its rate is the
    /// monitor's: with monitors of different rates it reports only one).
    fn sync_clock(&self, now: Instant) {
        let waits = self.waitable.get() != 0 && self.shared.modal_depth.get() == 0 && !crate::backend::timer_clock_forced();
        let source = if waits { FrameSource::Display } else { FrameSource::Timer };
        let interval = self.monitor.get().frame_interval;
        let compositor = settings::compositor_frame(now).filter(|(_, period, _)| period.abs_diff(interval) < interval / 10);
        self.update_clock(|c| match compositor {
            Some((at, period, count)) => {
                c.set_source(c.interval(), source);
                c.feedback(at, Some(period), Some(count));
            }
            None => c.set_source(interval, source),
        });
    }

    /// See `Window::request_frame`.
    pub fn request_frame(&self) -> Option<FrameTime> {
        let now = Instant::now();
        self.sync_clock(now);
        self.update_clock(|c| c.request(now))
    }

    /// A frame was shown: the clock waits for the display.
    pub fn frame_shown(&self) {
        self.update_clock(|c| c.presented(Instant::now()));
    }

    /// The frame event that a timer owes, and when to look again. See
    /// `Shared::collect_redraws`.
    pub fn poll_frame(&self, now: Instant) -> (Option<FrameTime>, Option<Duration>) {
        self.update_clock(|c| (c.poll(now), c.deadline().map(|d| d.saturating_duration_since(now))))
    }

    /// The handle to wait on for this window's next frame: its
    /// swapchain's waitable object, while the app waits for a frame event
    /// and the swapchain drives the clock.
    pub fn frame_waitable(&self) -> Option<HANDLE> {
        let clock = self.clock.get();
        (clock.source() == FrameSource::Display && clock.deadline().is_some()).then(|| self.waitable.get()).filter(|h| *h != 0)
    }

    /// The swapchain's waitable object was signaled: the display takes a
    /// new frame.
    pub fn display_frame(&self) {
        if let Some(time) = self.update_clock(|c| c.display_frame(Instant::now())) {
            self.push(Event::Frame { window: self.id, time });
        }
    }

    /// Device pixels of a mouse message to logical pixels.
    pub(super) fn to_logical(&self, x: i32, y: i32) -> (f32, f32) {
        let scale = self.scale.get();
        (x as f32 / scale, y as f32 / scale)
    }

    /// True for an open popup that takes the keyboard and closes on a
    /// press elsewhere.
    pub fn grabs(&self) -> bool {
        self.hwnd() != 0 && self.popup.as_ref().is_some_and(|p| p.grab)
    }

    /// The parent of an open popup.
    pub fn popup_parent(&self) -> Option<WindowId> {
        self.popup.as_ref().filter(|_| self.hwnd() != 0).map(|p| p.parent)
    }

    /// Sends `CloseRequested` to a popup, once.
    pub fn request_close(&self) {
        if let Some(popup) = &self.popup
            && !popup.close_sent.replace(true)
        {
            self.push(Event::CloseRequested { window: self.id });
        }
    }

    /// True when the point (device pixels) is inside the client area.
    pub(super) fn in_client(&self, x: i32, y: i32) -> bool {
        let (w, h) = self.client.get();
        x >= 0 && y >= 0 && (x as u32) < w && (y as u32) < h
    }

    /// Sends `Resized` when the client size or the scale differs from the
    /// last one we told the app.
    fn report_size(&self) {
        let (w, h) = self.client.get();
        let scale = self.scale.get();
        if self.reported.replace((w, h, scale)) == (w, h, scale) {
            return;
        }
        trace!("window {}: {w}x{h} device pixels, scale {scale}", self.id.0);
        // a new size shows at once
        self.update_clock(DisplayClock::reset);
        self.push(Event::Resized { window: self.id, width: logical_size(w, scale), height: logical_size(h, scale), scale });
    }

    /// Reads the client size from Windows.
    fn read_client_size(&self) {
        let mut rect = RECT::default();
        // SAFETY: `rect` is a valid buffer.
        if unsafe { GetClientRect(self.hwnd(), &mut rect) } != 0 {
            self.client.set(((rect.right - rect.left).max(1) as u32, (rect.bottom - rect.top).max(1) as u32));
        }
    }

    /// Looks up the monitor again when the window is on another one now
    /// (or `force`: the monitor's own settings changed).
    fn check_monitor(&self, force: bool) {
        // SAFETY: MonitorFromWindow takes any window handle.
        let handle = unsafe { MonitorFromWindow(self.hwnd(), MONITOR_DEFAULTTONEAREST) };
        if force || handle != self.monitor.get().handle {
            let info = MonitorInfo::of(self.hwnd());
            trace!("window {}: monitor {:?}", self.id.0, info);
            self.monitor.set(info);
        }
    }

    /// A logical client size as a window size (frame included) at the
    /// window's DPI.
    fn frame_size(&self, width: u32, height: u32) -> (i32, i32) {
        let scale = self.scale.get();
        let (w, h) = physical_size(width, height, scale);
        let mut rect = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
        // SAFETY: a valid rectangle.
        unsafe { AdjustWindowRectExForDpi(&mut rect, self.style, 0, self.ex_style, (scale * USER_DEFAULT_SCREEN_DPI as f32).round() as u32) };
        (rect.right - rect.left, rect.bottom - rect.top)
    }

    /// One message. `None`: not handled here, `DefWindowProcW` does it.
    fn message(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let hwnd = self.hwnd();
        match msg {
            WM_GETMINMAXINFO => {
                let (w, h) = self.min_size.get()?;
                let (w, h) = self.frame_size(w, h);
                // SAFETY: for WM_GETMINMAXINFO, lparam points to a MINMAXINFO.
                let info = unsafe { &mut *(lparam as *mut MINMAXINFO) };
                info.ptMinTrackSize = POINT { x: w, y: h };
                Some(0)
            }
            WM_SIZE => {
                // A minimized window has no client area: keep the last size.
                let minimized = wparam == SIZE_MINIMIZED;
                if self.minimized.replace(minimized) != minimized {
                    // a minimized window cannot be seen (Page Visibility)
                    let change = if minimized { crate::Lifecycle::Hidden } else { crate::Lifecycle::Shown };
                    self.push(Event::Lifecycle { window: self.id, change });
                }
                if wparam != SIZE_MINIMIZED {
                    let l = lparam as usize;
                    self.client.set((loword(l).max(1), hiword(l).max(1)));
                    self.check_monitor(false);
                    self.report_size();
                    self.clip_cursor();
                }
                Some(0)
            }
            WM_MOVE => {
                self.check_monitor(false);
                self.clip_cursor();
                None
            }
            WM_INPUT => {
                self.on_raw_input(lparam);
                // DefWindowProcW frees the packet.
                None
            }
            WM_DISPLAYCHANGE => {
                // resolution, refresh rate or rotation of a monitor changed
                self.check_monitor(true);
                self.request_redraw();
                None
            }
            WM_DPICHANGED => {
                // The window went to a monitor with another DPI, or the
                // user changed the scale in the settings. Windows suggests
                // a new window rectangle (the same logical size); taking
                // it also keeps the window under the pointer while it is
                // dragged between monitors.
                let dpi = hiword(wparam);
                self.scale.set(dpi as f32 / USER_DEFAULT_SCREEN_DPI as f32);
                trace!("window {}: DPI changed to {dpi}", self.id.0);
                // SAFETY: for WM_DPICHANGED, lparam points to a RECT that
                // lives during the message.
                unsafe {
                    let r = *(lparam as *const RECT);
                    // Sends WM_SIZE (handled above) before it returns.
                    SetWindowPos(hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                self.check_monitor(true);
                // The size in device pixels may be the same: the scale
                // alone is a change for the app.
                self.report_size();
                self.ime_place();
                Some(0)
            }
            WM_PAINT => {
                // Windows wants the window drawn (it was uncovered).
                // Mark it as drawn (or WM_PAINT comes again at once) and
                // ask the app for a frame.
                // SAFETY: a null rectangle validates the whole client area.
                unsafe { ValidateRect(hwnd, null()) };
                self.lost_pixels.set(true);
                self.update_pacer(FramePacer::request_now);
                self.update_clock(DisplayClock::reset);
                Some(0)
            }
            // The app draws every pixel: erasing first would only flicker.
            WM_ERASEBKGND => Some(1),
            WM_POWERBROADCAST => {
                // every top-level window gets it: `Shared` tells the app once
                match wparam {
                    PBT_APMSUSPEND => self.shared.set_frozen(true),
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => self.shared.set_frozen(false),
                    _ => {}
                }
                Some(1)
            }
            WM_QUERYENDSESSION => {
                // log off or shut down: the app hears it once; with unsaved
                // work (`Platform::set_prevent_quit`) Windows waits and
                // shows why
                self.shared.quit_requested();
                if crate::quit_prevented() {
                    let reason = to_wide("Unsaved work");
                    // SAFETY: a live window, a NUL-ended text.
                    unsafe { ShutdownBlockReasonCreate(hwnd, reason.as_ptr()) };
                    Some(0)
                } else {
                    Some(1)
                }
            }
            WM_ENDSESSION => {
                if wparam == 0 {
                    // the log off was cancelled: a later one is told again
                    self.shared.quit_cancelled();
                    // SAFETY: a live window.
                    unsafe { ShutdownBlockReasonDestroy(hwnd) };
                }
                Some(0)
            }
            WM_CLOSE => {
                // The close button, Alt+F4, or the taskbar. The app
                // decides; the window stays until it drops its `Window`.
                self.push(Event::CloseRequested { window: self.id });
                Some(0)
            }
            WM_SETFOCUS => {
                trace!("window {}: focus in", self.id.0);
                self.push(Event::Focused { window: self.id, focused: true });
                Some(0)
            }
            WM_KILLFOCUS => {
                trace!("window {}: focus out", self.id.0);
                self.unlock_pointer(true);
                self.input_focus_lost();
                self.ime_focus_lost();
                self.push(Event::Focused { window: self.id, focused: false });
                Some(0)
            }
            WM_DESTROY => {
                self.unlock_pointer(false);
                self.revoke_drop_target();
                None
            }
            // A click must not make a popup the active window.
            WM_MOUSEACTIVATE if self.popup.is_some() => Some(MA_NOACTIVATE),
            WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => {
                // A press on a title bar or border: outside every popup.
                self.shared.close_popups(None);
                None
            }
            WM_ACTIVATEAPP if wparam == 0 => {
                // Another program became active: the user clicked there
                // or switched with Alt+Tab. Menus close.
                self.shared.close_popups(None);
                None
            }
            WM_SETCURSOR if loword(lparam as usize) == HTCLIENT => {
                // A locked pointer shows no cursor.
                let cursor = if self.pointer_locked() { 0 } else { self.cursor.get() };
                // SAFETY: the handle is a system cursor (never freed), or none.
                unsafe { SetCursor(cursor) };
                Some(1)
            }
            WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
                // The user changed something in the settings. Every
                // top-level window gets this; `refresh_settings` does
                // nothing when nothing we use changed. The languages and
                // the regional format ("intl") are read again too.
                if msg == WM_SETTINGCHANGE {
                    crate::locale::changed();
                }
                self.shared.refresh_settings();
                None
            }
            WM_ENTERSIZEMOVE | WM_ENTERMENULOOP => {
                self.shared.modal_enter();
                None
            }
            WM_EXITSIZEMOVE | WM_EXITMENULOOP => {
                self.shared.modal_exit();
                self.clip_cursor();
                None
            }
            // Alt alone, or F10: Windows would enter the (missing) menu
            // bar and eat the next key. Alt+Space (lparam is the space)
            // still opens the window menu.
            WM_SYSCOMMAND if wparam & 0xFFF0 == SC_KEYMENU && lparam == 0 => Some(0),

            WM_MOUSEMOVE | WM_MOUSELEAVE | WM_CAPTURECHANGED | WM_MOUSEWHEEL | WM_MOUSEHWHEEL => self.on_mouse(msg, wparam, lparam),
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP => {
                self.on_mouse(msg, wparam, lparam)
            }
            WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERLEAVE | WM_POINTERCAPTURECHANGED => self.on_pointer(msg, wparam, lparam),
            WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => self.on_key(msg, wparam, lparam),
            WM_CHAR | WM_SYSCHAR | WM_UNICHAR => self.on_char(msg, wparam),
            WM_IME_SETCONTEXT | WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION | WM_IME_ENDCOMPOSITION => self.on_ime(msg, wparam, lparam),
            _ => None,
        }
    }
}

/// The window procedure of all our windows.
pub unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: GWLP_USERDATA is 0 (during creation, after destruction) or
    // the pointer from `Rc::into_raw` that `create` stored: the window
    // owns one reference until WM_NCDESTROY.
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        // Our own reference for this call: the window may be destroyed
        // while the message is handled.
        Rc::increment_strong_count(ptr);
        let state = Rc::from_raw(ptr);
        if msg == WM_NCDESTROY {
            // The last message of a window: give the window's reference back.
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            state.hwnd.set(0);
            drop(Rc::from_raw(ptr));
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let result = match state.message(msg, wparam, lparam) {
            Some(result) => result,
            None => DefWindowProcW(hwnd, msg, wparam, lparam),
        };
        state.shared.modal_tick();
        result
    }
}

/// The Win32 cursor for a cursor icon. Windows has no grab cursors: the
/// hand and the four arrows are the closest.
fn load_cursor(icon: CursorIcon) -> HCURSOR {
    let id = match icon {
        CursorIcon::Default => IDC_ARROW,
        CursorIcon::Pointer | CursorIcon::Grab => IDC_HAND,
        CursorIcon::Text => IDC_IBEAM,
        CursorIcon::Move | CursorIcon::Grabbing => IDC_SIZEALL,
        CursorIcon::ResizeHorizontal => IDC_SIZEWE,
        CursorIcon::ResizeVertical => IDC_SIZENS,
        CursorIcon::ResizeNwse => IDC_SIZENWSE,
        CursorIcon::ResizeNesw => IDC_SIZENESW,
        CursorIcon::NotAllowed => IDC_NO,
        CursorIcon::Crosshair => IDC_CROSS,
    };
    // SAFETY: with a null module, the "name" is the number of a system
    // cursor. System cursors are shared and never freed.
    unsafe { LoadCursorW(0, id as *const u16) }
}

/// Where a new window goes and how it looks.
struct Frame {
    style: u32,
    ex_style: u32,
    /// The window that owns a popup, else 0.
    owner: HWND,
    /// The screen position of a popup. `None`: Windows picks the place.
    at: Option<(i32, i32)>,
    popup: Option<PopupState>,
}

impl Frame {
    /// A normal window with a title bar.
    fn normal(desc: &WindowDesc) -> Frame {
        let mut style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        if desc.resizable {
            style |= WS_THICKFRAME | WS_MAXIMIZEBOX;
        }
        if !desc.decorations {
            // no title bar and no border
            style = WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        }
        Frame { style, ex_style: 0, owner: 0, at: None, popup: None }
    }

    /// A popup next to its anchor in the parent window, moved as needed
    /// to stay inside the monitor's work area (the screen without the
    /// taskbar).
    fn popup(shared: &Shared, desc: &WindowDesc, popup: &Popup) -> Result<Frame, Error> {
        let parent = shared
            .open_windows()
            .into_iter()
            .find(|w| w.id() == popup.parent && w.hwnd() != 0)
            .ok_or_else(|| Error(format!("popup: the parent window {} is closed", popup.parent.0)))?;
        let scale = parent.scale();
        let px = |v: f32| (v * scale).round() as i32;
        let (ax, ay, aw, ah) = popup.anchor;
        // The anchor's corner: from the parent's client area to the screen.
        let mut corner = POINT { x: px(ax as f32), y: px(ay as f32) };
        // SAFETY: a valid point and a live window.
        unsafe { ClientToScreen(parent.hwnd(), &mut corner) };
        let work = settings::work_area(corner);
        let (w, h) = physical_size(desc.width.max(1), desc.height.max(1), scale);
        let anchor = (corner.x, corner.y, px(aw as f32), px(ah as f32));
        let area = (work.left, work.top, work.right - work.left, work.bottom - work.top);
        let (x, y) = place_popup(anchor, (w as i32, h as i32), area);
        Ok(Frame {
            style: WS_POPUP | WS_CLIPCHILDREN,
            // No taskbar button, and never the active window.
            ex_style: WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            owner: parent.hwnd(),
            at: Some((x, y)),
            popup: Some(PopupState { parent: popup.parent, grab: popup.grab, close_sent: Cell::new(false) }),
        })
    }
}

/// Makes a window and shows it.
pub fn create(shared: &Rc<Shared>, id: WindowId, desc: &WindowDesc) -> Result<Box<dyn WindowImpl>, Error> {
    let Frame { style, ex_style, owner, at, popup } = match &desc.popup {
        Some(popup) => Frame::popup(shared, desc, popup)?,
        None => Frame::normal(desc),
    };
    let is_popup = popup.is_some();
    // A transparent window shows only what DirectComposition puts on it
    // (the Direct3D 12 swapchain with alpha): see rf-d3d12, swapchain.rs.
    let ex_style = if desc.transparent { ex_style | WS_EX_NOREDIRECTIONBITMAP } else { ex_style };
    // a popup's place, else a place asked for (a window opened again where it was)
    let (x, y) = at.or(desc.position.filter(|_| !is_popup)).unwrap_or((CW_USEDEFAULT, CW_USEDEFAULT));
    let class = to_wide(CLASS_NAME);
    let title = to_wide(&desc.title);
    // SAFETY: the class is registered, the strings end with a NUL. The
    // window procedure runs during these calls; until GWLP_USERDATA is
    // set it only calls DefWindowProcW.
    unsafe {
        // The place decides the monitor. The size is set below, when the
        // monitor's DPI is known.
        let hwnd = CreateWindowExW(ex_style, class.as_ptr(), title.as_ptr(), style, x, y, CW_USEDEFAULT, CW_USEDEFAULT, owner, 0, shared.hinstance, null_mut());
        if hwnd == 0 {
            return Err(last_error("CreateWindowExW"));
        }
        let dpi = GetDpiForWindow(hwnd).max(1);
        let scale = dpi as f32 / USER_DEFAULT_SCREEN_DPI as f32;
        let state = Rc::new(WindowState {
            shared: shared.clone(),
            id,
            hwnd: Cell::new(hwnd),
            client: Cell::new((1, 1)),
            minimized: Cell::new(false),
            lost_pixels: Cell::new(true),
            shown: Cell::new(None),
            scale: Cell::new(scale),
            reported: Cell::new((0, 0, 0.0)),
            pacer: Cell::new(FramePacer::requested()),
            clock: Cell::new(DisplayClock::new(MonitorInfo::of(hwnd).frame_interval, FrameSource::Timer)),
            waitable: Cell::new(0),
            monitor: Cell::new(MonitorInfo::of(hwnd)),
            cursor: Cell::new(load_cursor(CursorIcon::Default)),
            popup,
            input: InputState::default(),
            ime: ImeData::default(),
            drop: DropState::default(),
            style,
            ex_style,
            min_size: Cell::new(desc.min_size.filter(|_| desc.resizable)),
            transparent: desc.transparent,
            material: Cell::new(crate::Material::None),
            visible: Cell::new(true),
            windowed: Cell::new(None),
        });
        // From here on the window procedure sees the state.
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(state.clone()) as isize);

        // The wanted client size in device pixels, plus title bar and
        // borders at this DPI (a popup has none).
        let (width, height) = physical_size(desc.width.max(1), desc.height.max(1), scale);
        let mut rect = RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 };
        AdjustWindowRectExForDpi(&mut rect, style, 0, ex_style, dpi);
        SetWindowPos(hwnd, 0, 0, 0, rect.right - rect.left, rect.bottom - rect.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);

        settings::set_dark_title_bar(hwnd, shared.settings.get().appearance.dark);
        if desc.transparent && desc.material != crate::Material::None {
            state.material.set(settings::set_backdrop(hwnd, desc.material));
        }
        // The input method is off until the app allows it.
        state.ime_associate(false);
        state.register_drop_target();

        // The first events, the same on every backend: the size, then a
        // frame. (WM_SIZE during SetWindowPos reported the size already,
        // unless Windows made the window smaller than asked: a screen
        // that is too small.)
        state.read_client_size();
        state.report_size();
        shared.windows.borrow_mut().push(Rc::downgrade(&state));
        trace!("window {}: created, hwnd {hwnd:#x}, dpi {dpi}, popup {is_popup}", id.0);

        // A normal window is shown and activated (WM_SETFOCUS: `Focused`).
        // A popup is shown without taking the activation from its parent.
        ShowWindow(hwnd, if is_popup { SW_SHOWNOACTIVATE } else { SW_SHOW });
        Ok(Box::new(WindowsWindow { state }))
    }
}

/// The app's handle of a window.
struct WindowsWindow {
    state: Rc<WindowState>,
}

impl Drop for WindowsWindow {
    fn drop(&mut self) {
        let hwnd = self.state.hwnd();
        if hwnd != 0 {
            // SAFETY: the window is ours and alive (hwnd is set to 0 at
            // WM_NCDESTROY). Sends WM_DESTROY and WM_NCDESTROY before it
            // returns.
            unsafe { DestroyWindow(hwnd) };
        }
        // Events of a closed window are of no use to anybody.
        let id = self.state.id;
        self.state.shared.events.borrow_mut().retain(|e| e.window() != id);
    }
}

impl WindowsWindow {
    /// Copy the frame to the window with GDI: all of it, or the boxes of
    /// `damage` (what differs from the last frame).
    ///
    /// Windows keeps the pixels of a window (the desktop compositor has
    /// them), so a box that did not change needs no copy. After `WM_PAINT`
    /// or a new size the whole frame goes (`State::lost_pixels`).
    fn present_boxes(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32, damage: Option<&[DamageRect]>) -> Result<(), Error> {
        let hwnd = self.state.hwnd();
        if hwnd == 0 {
            return Err(Error("present: the window is closed".into()));
        }
        let whole = [DamageRect { x: 0, y: 0, width, height }];
        let kept = !self.state.lost_pixels.get() && self.state.shown.get() == Some((width, height));
        let boxes = damage.filter(|_| kept).unwrap_or(&whole);
        // SAFETY: a live window; the DC is released below.
        let dc = unsafe { GetDC(hwnd) };
        if dc == 0 {
            return Err(last_error("present: GetDC"));
        }
        let mut failed = false;
        for b in boxes.iter().filter_map(|b| b.inside(width, height)) {
            // The rows of the box are given to GDI as a bitmap of their own:
            // `b.height` rows from top to bottom (negative height), 32 bits
            // per pixel. 0xAARRGGBB in memory is blue, green, red, alpha:
            // what GDI calls BI_RGB. GDI ignores the alpha byte. The bitmap
            // is `stride` pixels wide; the box starts `b.x` pixels into it.
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: stride as i32,
                    biHeight: -(b.height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [0],
            };
            let rows = &pixels[b.y as usize * stride as usize..];
            // SAFETY: `info` describes `rows`: `b.height` rows of `stride`
            // pixels, of which GDI reads `b.width` from column `b.x`
            // (`Window::present` checked that the frame is in the slice, and
            // the box is inside the frame). GDI copies the pixels before
            // the call returns.
            let copied = unsafe { SetDIBitsToDevice(dc, b.x as i32, b.y as i32, b.width, b.height, b.x as i32, 0, 0, b.height, rows.as_ptr().cast::<c_void>(), &info, DIB_RGB_COLORS) };
            failed |= copied == 0;
        }
        // SAFETY: the DC from GetDC above.
        unsafe { ReleaseDC(hwnd, dc) };
        if failed {
            // nothing is sure about the window's pixels now
            self.state.lost_pixels.set(true);
            return Err(last_error("present: SetDIBitsToDevice"));
        }
        self.state.lost_pixels.set(false);
        self.state.shown.set(Some((width, height)));
        self.state.update_pacer(|pacer| pacer.presented(Instant::now()));
        self.state.frame_shown();
        Ok(())
    }
}

impl WindowImpl for WindowsWindow {
    fn id(&self) -> WindowId {
        self.state.id
    }

    fn position(&self) -> Option<(i32, i32)> {
        let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        // SAFETY: a valid rectangle; a closed window makes the call fail.
        (unsafe { GetWindowRect(self.state.hwnd.get(), &mut rect) } != 0).then_some((rect.left, rect.top))
    }

    fn size(&self) -> (u32, u32, f32) {
        let (w, h) = self.state.client.get();
        let scale = self.state.scale.get();
        (logical_size(w, scale), logical_size(h, scale), scale)
    }

    fn physical_size(&self) -> (u32, u32) {
        // Nothing can be shown in a minimized window (a swapchain cannot
        // even be made for it): (0, 0) tells the app to skip the frame.
        if self.state.minimized.get() { (0, 0) } else { self.state.client.get() }
    }

    fn subpixel(&self) -> Subpixel {
        self.state.monitor.get().subpixel(self.state.shared.settings.get().cleartype)
    }

    fn transparent(&self) -> bool {
        self.state.transparent
    }

    fn set_material(&mut self, material: crate::Material) {
        // only a transparent window lets a backdrop through
        if self.state.transparent && self.state.hwnd() != 0 {
            self.state.material.set(settings::set_backdrop(self.state.hwnd(), material));
        }
    }

    fn material(&self) -> crate::Material {
        self.state.material.get()
    }

    fn set_title(&mut self, title: &str) {
        let title = to_wide(title);
        // SAFETY: the string ends with a NUL. A destroyed window (hwnd 0)
        // makes the call fail, nothing else.
        unsafe { SetWindowTextW(self.state.hwnd(), title.as_ptr()) };
    }

    fn set_size(&mut self, width: u32, height: u32) {
        if self.state.windowed.get().is_some() {
            return; // fullscreen keeps the monitor's size
        }
        let (w, h) = self.state.frame_size(width, height);
        // SAFETY: a live window or 0 (then the call fails). WM_SIZE reports the size.
        unsafe { SetWindowPos(self.state.hwnd(), 0, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    fn set_min_size(&mut self, size: Option<(u32, u32)>) {
        self.state.min_size.set(size);
        if let Some((w, h)) = size {
            let (cw, ch, _) = self.size();
            if cw < w || ch < h {
                self.set_size(cw.max(w), ch.max(h));
            }
        }
    }

    fn set_position(&mut self, x: i32, y: i32) {
        // SAFETY: a live window or 0 (then the call fails).
        unsafe { SetWindowPos(self.state.hwnd(), 0, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    fn set_visible(&mut self, visible: bool) {
        if self.state.visible.replace(visible) != visible && !self.state.minimized.get() {
            let change = if visible { crate::Lifecycle::Shown } else { crate::Lifecycle::Hidden };
            self.state.push(Event::Lifecycle { window: self.state.id, change });
        }
        // SAFETY: a live window or 0 (then the call fails).
        unsafe { ShowWindow(self.state.hwnd(), if visible { SW_SHOW } else { SW_HIDE }) };
    }

    fn is_visible(&self) -> bool {
        self.state.visible.get()
    }

    fn focus(&mut self) {
        // SAFETY: a live window or 0 (then the call fails). Windows may
        // refuse (only flash the taskbar button) when another app is active.
        unsafe { SetForegroundWindow(self.state.hwnd()) };
    }

    fn set_fullscreen(&mut self, fullscreen: bool) {
        let s = &self.state;
        let hwnd = s.hwnd();
        if hwnd == 0 || s.popup.is_some() || fullscreen == s.windowed.get().is_some() {
            return;
        }
        // SAFETY: a live window; valid buffers. SetWindowPos sends WM_SIZE.
        unsafe {
            if fullscreen {
                let mut rect = RECT::default();
                GetWindowRect(hwnd, &mut rect);
                s.windowed.set(Some(rect));
                let mut monitor = MONITORINFOEXW { cbSize: size_of::<MONITORINFOEXW>() as u32, ..Default::default() };
                GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut monitor);
                let m = monitor.rcMonitor;
                SetWindowLongPtrW(hwnd, GWL_STYLE, ((s.style & !(WS_CAPTION | WS_THICKFRAME)) | WS_POPUP) as isize);
                SetWindowPos(hwnd, 0, m.left, m.top, m.right - m.left, m.bottom - m.top, SWP_NOZORDER | SWP_FRAMECHANGED);
            } else if let Some(r) = s.windowed.take() {
                SetWindowLongPtrW(hwnd, GWL_STYLE, s.style as isize);
                SetWindowPos(hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_FRAMECHANGED);
            }
        }
    }

    fn is_fullscreen(&self) -> bool {
        self.state.windowed.get().is_some()
    }

    fn set_maximized(&mut self, maximized: bool) {
        if self.state.popup.is_some() || self.state.windowed.get().is_some() {
            return;
        }
        // SAFETY: a live window or 0 (then the call fails). Sends WM_SIZE.
        unsafe { ShowWindow(self.state.hwnd(), if maximized { SW_MAXIMIZE } else { SW_RESTORE }) };
    }

    fn is_maximized(&self) -> bool {
        // SAFETY: a live window or 0 (then the answer is no).
        unsafe { IsZoomed(self.state.hwnd()) != 0 }
    }

    fn set_cursor(&mut self, cursor: CursorIcon) {
        let handle = load_cursor(cursor);
        self.state.cursor.set(handle);
        // WM_SETCURSOR only comes when the mouse moves: change the cursor
        // now when the pointer is over us (a locked pointer shows none).
        if self.state.input.hovered() && !self.state.pointer_locked() {
            // SAFETY: a system cursor.
            unsafe { SetCursor(handle) };
        }
    }

    fn set_pointer_lock(&mut self, lock: bool) -> bool {
        if lock {
            return self.state.lock_pointer();
        }
        self.state.unlock_pointer(false);
        false
    }

    fn pointer_locked(&self) -> bool {
        self.state.pointer_locked()
    }

    fn request_redraw(&mut self) {
        self.state.request_redraw();
    }

    fn request_frame(&mut self) -> Option<FrameTime> {
        self.state.request_frame()
    }

    fn will_present(&mut self, _width: u32, _height: u32) {
        self.state.frame_shown();
    }

    fn presented(&mut self, _at: Instant) {
        self.state.frame_shown();
    }

    fn frame_interval(&self) -> Duration {
        self.state.clock.get().interval()
    }

    fn set_frame_waitable(&mut self, handle: Option<*mut c_void>) {
        self.state.waitable.set(handle.map_or(0, |h| h as HANDLE));
    }

    fn present(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32) -> Result<(), Error> {
        self.present_boxes(pixels, width, height, stride, None)
    }

    fn present_damaged(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32, damage: &[DamageRect]) -> Result<(), Error> {
        self.present_boxes(pixels, width, height, stride, Some(damage))
    }

    fn raw_handle(&self) -> RawHandle {
        RawHandle::Win32 { hwnd: self.state.hwnd() as *mut c_void, hinstance: self.state.shared.hinstance as *mut c_void }
    }

    fn set_selection(&mut self, selection: Selection, data: MimeData) {
        if let Err(e) = clipboard::set(self.state.hwnd(), selection, &data) {
            trace!("window {}: copy to the clipboard failed: {e}", self.state.id.0);
        }
    }

    fn request_selection(&mut self, selection: Selection, want: Want) {
        // On Windows the clipboard is read at once; the answer still
        // comes as an event, like on the other backends.
        let event = clipboard::request(self.state.hwnd(), self.state.id, selection, &want);
        self.state.push(event);
    }

    fn accept_drop(&mut self, mime: Option<&str>, action: DragAction) {
        self.state.accept_drop(mime, action);
    }

    fn start_drag(&mut self, data: MimeData, actions: &[DragAction], _icon: Option<&DragIcon>) {
        // The message loop runs the drag at the next `wait_events` (see
        // `dnd.rs`). A second request before that replaces the first.
        let drag = DragOut { window: self.state.id, data, actions: actions.to_vec() };
        *self.state.shared.pending_drag.borrow_mut() = Some(drag);
    }

    fn set_ime_allowed(&mut self, allowed: bool) {
        self.state.ime_set_allowed(allowed);
    }

    fn reset_ime(&mut self) {
        self.state.ime_reset();
    }

    fn set_ime_cursor_area(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.state.ime_set_area(x, y, width, height);
    }
}
