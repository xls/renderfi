//! One window: creation, the window procedure, size and DPI, focus, the
//! cursor and the CPU present path.
//!
//! Mouse and keyboard messages are in `input.rs`, IME messages in `ime.rs`.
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

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::time::Instant;

use super::ffi::*;
use super::ime::ImeData;
use super::input::InputState;
use super::settings::{self, MonitorInfo};
use super::{Shared, clipboard, last_error};
use crate::backend::pacer::{FramePacer, Pace};
use crate::backend::{WindowImpl, trace};
use crate::utf16::to_wide;
use crate::{CursorIcon, Error, Event, RawHandle, Subpixel, WindowDesc, WindowId, logical_size, physical_size};

/// The window class of all our windows.
pub const CLASS_NAME: &str = "renderfi.window";

pub struct WindowState {
    pub(super) shared: Rc<Shared>,
    id: WindowId,
    /// 0 once the Win32 window is destroyed.
    hwnd: Cell<HWND>,
    /// Size of the client area in device pixels (at least 1x1).
    client: Cell<(u32, u32)>,
    /// Device pixels per logical pixel: the window's DPI / 96.
    scale: Cell<f32>,
    /// The client size and scale of the last `Resized` event, so the app
    /// gets one event per change.
    reported: Cell<(u32, u32, f32)>,
    pacer: Cell<FramePacer>,
    monitor: Cell<MonitorInfo>,
    /// The cursor shown over the client area.
    cursor: Cell<HCURSOR>,
    pub(super) input: InputState,
    pub(super) ime: ImeData,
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

    pub fn request_redraw(&self) {
        let mut pacer = self.pacer.get();
        pacer.request();
        self.pacer.set(pacer);
    }

    /// See `Shared::collect_redraws`.
    pub fn poll_redraw(&self, now: Instant) -> Pace {
        let mut pacer = self.pacer.get();
        let pace = pacer.poll(now, self.monitor.get().frame_interval);
        self.pacer.set(pacer);
        pace
    }

    /// Device pixels of a mouse message to logical pixels.
    pub(super) fn to_logical(&self, x: i32, y: i32) -> (f32, f32) {
        let scale = self.scale.get();
        (x as f32 / scale, y as f32 / scale)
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

    /// One message. `None`: not handled here, `DefWindowProcW` does it.
    fn message(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let hwnd = self.hwnd();
        match msg {
            WM_SIZE => {
                // A minimized window has no client area: keep the last size.
                if wparam != SIZE_MINIMIZED {
                    let l = lparam as usize;
                    self.client.set((loword(l).max(1), hiword(l).max(1)));
                    self.check_monitor(false);
                    self.report_size();
                }
                Some(0)
            }
            WM_MOVE => {
                self.check_monitor(false);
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
                self.request_redraw();
                Some(0)
            }
            // The app draws every pixel: erasing first would only flicker.
            WM_ERASEBKGND => Some(1),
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
                self.input_focus_lost();
                self.ime_focus_lost();
                self.push(Event::Focused { window: self.id, focused: false });
                Some(0)
            }
            WM_SETCURSOR if loword(lparam as usize) == HTCLIENT => {
                // SAFETY: the handle is a system cursor (never freed).
                unsafe { SetCursor(self.cursor.get()) };
                Some(1)
            }
            WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
                // The user changed something in the settings. Every
                // top-level window gets this; `refresh_settings` does
                // nothing when nothing we use changed.
                self.shared.refresh_settings();
                None
            }
            WM_ENTERSIZEMOVE | WM_ENTERMENULOOP => {
                self.shared.modal_enter();
                None
            }
            WM_EXITSIZEMOVE | WM_EXITMENULOOP => {
                self.shared.modal_exit();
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

/// Makes a window and shows it.
pub fn create(shared: &Rc<Shared>, id: WindowId, desc: &WindowDesc) -> Result<Box<dyn WindowImpl>, Error> {
    let mut style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    if desc.resizable {
        style |= WS_THICKFRAME | WS_MAXIMIZEBOX;
    }
    let ex_style = 0;
    let class = to_wide(CLASS_NAME);
    let title = to_wide(&desc.title);
    // SAFETY: the class is registered, the strings end with a NUL. The
    // window procedure runs during these calls; until GWLP_USERDATA is
    // set it only calls DefWindowProcW.
    unsafe {
        // Windows picks the place (and with it the monitor). The size is
        // set below, when the monitor's DPI is known.
        let hwnd = CreateWindowExW(ex_style, class.as_ptr(), title.as_ptr(), style, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0, shared.hinstance, null_mut());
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
            scale: Cell::new(scale),
            reported: Cell::new((0, 0, 0.0)),
            pacer: Cell::new(FramePacer::default()),
            monitor: Cell::new(MonitorInfo::of(hwnd)),
            cursor: Cell::new(load_cursor(CursorIcon::Default)),
            input: InputState::default(),
            ime: ImeData::default(),
        });
        // From here on the window procedure sees the state.
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(state.clone()) as isize);

        // The wanted client size in device pixels, plus title bar and
        // borders at this DPI.
        let (width, height) = physical_size(desc.width.max(1), desc.height.max(1), scale);
        let mut rect = RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 };
        AdjustWindowRectExForDpi(&mut rect, style, 0, ex_style, dpi);
        SetWindowPos(hwnd, 0, 0, 0, rect.right - rect.left, rect.bottom - rect.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);

        settings::set_dark_title_bar(hwnd, shared.settings.get().appearance.is_dark());
        // The input method is off until the app allows it.
        state.ime_associate(false);

        // The first events, the same on every backend: the size, then a
        // frame. (WM_SIZE during SetWindowPos reported the size already,
        // unless Windows made the window smaller than asked: a screen
        // that is too small.)
        state.read_client_size();
        state.report_size();
        state.request_redraw();
        shared.windows.borrow_mut().push(Rc::downgrade(&state));
        trace!("window {}: created, hwnd {hwnd:#x}, dpi {dpi}", id.0);

        // Shows and activates the window (WM_SETFOCUS: `Focused`).
        ShowWindow(hwnd, SW_SHOW);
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
        self.state.shared.events.borrow_mut().retain(|e| crate::backend::headless::event_window(e) != id);
    }
}

impl WindowImpl for WindowsWindow {
    fn id(&self) -> WindowId {
        self.state.id
    }

    fn size(&self) -> (u32, u32, f32) {
        let (w, h) = self.state.client.get();
        let scale = self.state.scale.get();
        (logical_size(w, scale), logical_size(h, scale), scale)
    }

    fn physical_size(&self) -> (u32, u32) {
        self.state.client.get()
    }

    fn subpixel(&self) -> Subpixel {
        self.state.monitor.get().subpixel(self.state.shared.settings.get().cleartype)
    }

    fn set_title(&mut self, title: &str) {
        let title = to_wide(title);
        // SAFETY: the string ends with a NUL. A destroyed window (hwnd 0)
        // makes the call fail, nothing else.
        unsafe { SetWindowTextW(self.state.hwnd(), title.as_ptr()) };
    }

    fn set_cursor(&mut self, cursor: CursorIcon) {
        let handle = load_cursor(cursor);
        self.state.cursor.set(handle);
        // WM_SETCURSOR only comes when the mouse moves: change the cursor
        // now when the pointer is over us.
        if self.state.input.hovered() {
            // SAFETY: a system cursor.
            unsafe { SetCursor(handle) };
        }
    }

    fn request_redraw(&mut self) {
        self.state.request_redraw();
    }

    fn present(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32) -> Result<(), Error> {
        let hwnd = self.state.hwnd();
        if hwnd == 0 {
            return Err(Error("present: the window is closed".into()));
        }
        // Rows from top to bottom (negative height), 32 bits per pixel.
        // 0xAARRGGBB in memory is blue, green, red, alpha: what GDI calls
        // BI_RGB. GDI ignores the alpha byte. The bitmap is `stride`
        // pixels wide; only the first `width` of each row are copied.
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: stride as i32,
                biHeight: -(height as i32),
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
        // SAFETY: `info` describes `pixels` exactly: `height` rows of
        // `stride` pixels (`Window::present` checked the slice length).
        // GDI copies the pixels before the call returns.
        let copied = unsafe {
            let dc = GetDC(hwnd);
            if dc == 0 {
                return Err(last_error("present: GetDC"));
            }
            let copied = SetDIBitsToDevice(dc, 0, 0, width, height, 0, 0, 0, height, pixels.as_ptr().cast::<c_void>(), &info, DIB_RGB_COLORS);
            ReleaseDC(hwnd, dc);
            copied
        };
        if copied == 0 {
            return Err(last_error("present: SetDIBitsToDevice"));
        }
        let mut pacer = self.state.pacer.get();
        pacer.presented(Instant::now());
        self.state.pacer.set(pacer);
        Ok(())
    }

    fn raw_handle(&self) -> RawHandle {
        RawHandle::Win32 { hwnd: self.state.hwnd() as *mut c_void, hinstance: self.state.shared.hinstance as *mut c_void }
    }

    fn set_clipboard(&mut self, text: &str) {
        if let Err(e) = clipboard::set_text(self.state.hwnd(), text) {
            trace!("set_clipboard: {e}");
        }
    }

    fn request_clipboard(&mut self) {
        // On Windows the clipboard is read at once; the answer still
        // comes as an event, like on the other backends.
        let text = clipboard::get_text(self.state.hwnd());
        self.state.push(Event::Clipboard { window: self.state.id, text });
    }

    fn set_ime_allowed(&mut self, allowed: bool) {
        self.state.ime_set_allowed(allowed);
    }

    fn set_ime_cursor_area(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.state.ime_set_area(x, y, width, height);
    }
}
