//! Mouse and keyboard messages to events.
//!
//! # Keyboard
//!
//! Every key press gives two things, like on the other backends:
//!
//! - `Event::Key` from `WM_KEYDOWN` / `WM_KEYUP` (and the `SYS` forms,
//!   which Windows uses while Alt is held): the key, for shortcuts;
//! - `Event::Text` from `WM_CHAR`: the typed character, for text fields.
//!   `TranslateMessage` in the message loop makes `WM_CHAR` from key
//!   presses with the current keyboard layout (dead keys included).
//!
//! ## AltGr
//!
//! Layouts with an AltGr key (German, French, Polish, ...) use it to type
//! characters like `@` and `€`. Windows reports AltGr as left Ctrl plus
//! right Alt: pressing it sends a `VK_CONTROL` message that nobody typed,
//! then `VK_MENU`. An app that sees Ctrl+Alt+Q would run a shortcut
//! instead of typing `@`. So:
//!
//! - the made-up Ctrl message is dropped (see `is_altgr_ctrl`);
//! - while AltGr is down, `Modifiers` say neither `ctrl` nor `alt`
//!   (a real right Ctrl still counts);
//! - AltGr itself arrives as `Key::Unknown(VK_RMENU)`, not `Key::Alt`.
//!
//! # Mouse
//!
//! The window captures the mouse while a button is down, so a drag keeps
//! getting moves (and the button release) outside the window.
//!
//! # Touch and pens
//!
//! Fingers and pens come as pointer messages (`WM_POINTERDOWN`,
//! `WM_POINTERUPDATE`, `WM_POINTERUP`, `WM_POINTERLEAVE`,
//! `WM_POINTERCAPTURECHANGED`; Windows 8 and later), each pointer with its
//! own id: every finger of a multi-touch, a pen's hover and its barrel
//! button. `GetPointerType` tells the device. The mouse and a touchpad do
//! not use them (we do not call `EnableMouseInPointer`): their pointer
//! messages, if any come, go to `DefWindowProc`, which makes the mouse
//! messages. `win_pointer.rs` turns the messages into events (with tests).
//!
//! A handled pointer message makes no mouse message. Windows marks the
//! mouse messages it makes of a touch or a pen (`MI_WP_SIGNATURE` in
//! `GetMessageExtraInfo`); any such message that still comes is dropped,
//! so a finger never also clicks as the mouse.
//!
//! ## Pointer lock
//!
//! `Window::set_pointer_lock` holds the cursor on one pixel (`ClipCursor`
//! with a 1x1 rectangle), shows no cursor there (`WM_SETCURSOR` sets
//! none), and asks for raw mouse input (`RegisterRawInputDevices`, usage
//! page 1, usage 2) for the time of the lock. `WM_INPUT` then brings the
//! mouse's own moves, without acceleration (`pointer_lock::RawMouse`
//! turns the packets into deltas). Windows forgets the clip when windows
//! move, so it is set again after a move or a resize. `WM_KILLFOCUS`
//! ends the lock. At unlock the cursor goes back where it was.

use std::cell::{Cell, RefCell};

use super::ffi::*;
use super::window::WindowState;
use crate::backend::WHEEL_NOTCH_PX;
use crate::backend::pointer_lock::{MOUSE_VIRTUAL_DESKTOP, RawMouse};
use crate::backend::touch::Touches;
use crate::backend::win_pointer::{self, WM_POINTERCAPTURECHANGED, WM_POINTERDOWN, pointer_id, pointer_kind};
use crate::keysym::is_text;
use crate::utf16::Utf16Decoder;
use crate::vkey::{VK_CONTROL, VK_LWIN, VK_MENU, VK_PACKET, VK_PROCESSKEY, VK_RCONTROL, VK_RMENU, VK_RWIN, VK_SHIFT, key_from_vk};
use crate::{Event, Key, Modifiers, MouseButton, WheelSource};

/// `VK_LMENU`: the left Alt key.
const VK_LMENU: u32 = 0xA4;
/// Bits of the high word of a key message's `lParam`.
const KF_EXTENDED: u32 = 0x0100;
const KF_REPEAT: u32 = 0x4000;
/// The two extra mouse buttons (back, forward). The numbers are the ones
/// X11 uses, so apps see the same `MouseButton::Other` on every OS.
const BUTTON_BACK: u16 = 8;
const BUTTON_FORWARD: u16 = 9;

/// Input state of one window.
#[derive(Default)]
pub struct InputState {
    /// The app knows the pointer is over the window (it got moves and no
    /// `PointerLeft` yet).
    hovered: Cell<bool>,
    /// We asked Windows for `WM_MOUSELEAVE` (it must be asked again after
    /// every leave).
    tracking: Cell<bool>,
    /// The mouse buttons that are down, as `MK_*` bits.
    buttons: Cell<WPARAM>,
    /// Joins the two `WM_CHAR` messages of a character outside the basic
    /// plane.
    decoder: Cell<Utf16Decoder>,
    /// AltGr is down.
    altgr: Cell<bool>,
    /// The pointer lock: where the cursor was on the screen when the lock
    /// started (it goes back there). `None`: not locked.
    lock: Cell<Option<POINT>>,
    /// Turns the raw mouse packets of a lock into moves.
    raw_mouse: Cell<RawMouse>,
    /// The fingers and pens that are down (pointer messages).
    touches: RefCell<Touches>,
}

/// What `RegisterRawInputDevices` takes for the mouse: start sending
/// `WM_INPUT` to `target`, or stop (`target` 0).
fn raw_mouse_device(target: HWND) -> RAWINPUTDEVICE {
    let flags = if target == 0 { RIDEV_REMOVE } else { 0 };
    RAWINPUTDEVICE { usUsagePage: HID_USAGE_PAGE_GENERIC, usUsage: HID_USAGE_GENERIC_MOUSE, dwFlags: flags, hwndTarget: target }
}

impl InputState {
    pub fn hovered(&self) -> bool {
        self.hovered.get()
    }
}

/// True while the key is down (as of the message being handled).
fn key_down(vk: u32) -> bool {
    // SAFETY: reads the thread's keyboard state.
    unsafe { GetKeyState(vk as i32) < 0 }
}

impl WindowState {
    /// The modifier keys held now.
    pub(super) fn modifiers(&self) -> Modifiers {
        let altgr = self.input.altgr.get();
        Modifiers {
            shift: key_down(VK_SHIFT),
            // AltGr is Ctrl+Alt for Windows, but neither for the app.
            ctrl: key_down(if altgr { VK_RCONTROL } else { VK_CONTROL }),
            alt: key_down(if altgr { VK_LMENU } else { VK_MENU }),
            logo: key_down(VK_LWIN) || key_down(VK_RWIN),
        }
    }

    pub(super) fn pointer_locked(&self) -> bool {
        self.input.lock.get().is_some()
    }

    /// See `Window::set_pointer_lock`.
    pub(super) fn lock_pointer(&self) -> bool {
        if self.pointer_locked() {
            return true;
        }
        let hwnd = self.hwnd();
        let mut start = POINT::default();
        // SAFETY: plain calls with valid pointers to locals.
        unsafe {
            // Only the window with the keyboard focus: losing the focus
            // is what ends a lock.
            if hwnd == 0 || GetFocus() != hwnd || GetCursorPos(&mut start) == 0 {
                return false;
            }
            if RegisterRawInputDevices(&raw_mouse_device(hwnd), 1, size_of::<RAWINPUTDEVICE>() as u32) == 0 {
                return false;
            }
        }
        self.input.lock.set(Some(start));
        self.input.raw_mouse.set(RawMouse::default());
        self.clip_cursor();
        // SAFETY: no cursor is a valid cursor.
        unsafe { SetCursor(0) };
        true
    }

    /// Holds the cursor of a locked pointer on one pixel: where it is,
    /// or the middle of the client area when it is not over it (then the
    /// mouse buttons would go to another window). Called again after the
    /// window moved or changed its size, because Windows drops the clip
    /// then.
    pub(super) fn clip_cursor(&self) {
        if !self.pointer_locked() {
            return;
        }
        let hwnd = self.hwnd();
        let mut at = POINT::default();
        // SAFETY: valid pointers to locals; our own window.
        unsafe {
            GetCursorPos(&mut at);
            let mut inside = at;
            ScreenToClient(hwnd, &mut inside);
            if !self.in_client(inside.x, inside.y) {
                let (w, h) = self.client.get();
                at = POINT { x: w as i32 / 2, y: h as i32 / 2 };
                ClientToScreen(hwnd, &mut at);
            }
            ClipCursor(&RECT { left: at.x, top: at.y, right: at.x + 1, bottom: at.y + 1 });
        }
    }

    /// Ends the pointer lock, if there is one: the cursor is free, back
    /// where it was, and shows again. `by_system`: the app did not ask
    /// for it, so it is told.
    pub(super) fn unlock_pointer(&self, by_system: bool) {
        let Some(start) = self.input.lock.take() else { return };
        // SAFETY: a null rectangle frees the cursor; the other calls take
        // plain values.
        unsafe {
            ClipCursor(std::ptr::null());
            RegisterRawInputDevices(&raw_mouse_device(0), 1, size_of::<RAWINPUTDEVICE>() as u32);
            SetCursorPos(start.x, start.y);
            SetCursor(self.cursor.get());
        }
        if by_system {
            self.push(Event::PointerLockChanged { window: self.id(), locked: false });
        }
    }

    /// `WM_INPUT`: one raw mouse packet while the pointer is locked.
    pub(super) fn on_raw_input(&self, lparam: LPARAM) {
        if !self.pointer_locked() {
            return;
        }
        let mut raw = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        // SAFETY: `raw` is a buffer of `size` bytes. A packet that does
        // not fit (not a mouse) makes the call fail.
        let read = unsafe { GetRawInputData(lparam, RID_INPUT, (&raw mut raw).cast(), &mut size, size_of::<RAWINPUTHEADER>() as u32) };
        if read == u32::MAX || raw.header.dwType != RIM_TYPEMOUSE {
            return;
        }
        let mouse = raw.mouse;
        // What the positions of a tablet or a remote desktop span.
        let (cx, cy) = if mouse.usFlags & MOUSE_VIRTUAL_DESKTOP != 0 { (SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN) } else { (SM_CXSCREEN, SM_CYSCREEN) };
        // SAFETY: reads two system numbers.
        let screen = unsafe { (GetSystemMetrics(cx), GetSystemMetrics(cy)) };
        let mut decoder = self.input.raw_mouse.get();
        let delta = decoder.delta(mouse.usFlags, mouse.lLastX, mouse.lLastY, screen);
        self.input.raw_mouse.set(decoder);
        if let Some((dx, dy)) = delta {
            self.push(Event::PointerDelta { window: self.id(), dx, dy });
        }
    }

    pub(super) fn input_focus_lost(&self) {
        // Key releases go to the window that has the focus then.
        self.input.altgr.set(false);
        self.input.decoder.set(Utf16Decoder::default());
    }

    /// True when the `VK_CONTROL` message being handled is the one that
    /// Windows makes up for AltGr: the next message in the queue is then
    /// the right Alt key with the same time stamp.
    fn is_altgr_ctrl(&self) -> bool {
        let mut next = MSG::default();
        // SAFETY: looks at the next keyboard message without removing it.
        unsafe {
            let time = GetMessageTime() as u32;
            PeekMessageW(&mut next, self.hwnd(), WM_KEYDOWN, WM_SYSKEYUP, PM_NOREMOVE) != 0
                && matches!(next.message, WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP)
                && next.wParam as u32 == VK_MENU
                && hiword(next.lParam as usize) & KF_EXTENDED != 0
                && next.time == time
        }
    }

    pub(super) fn on_key(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let vk = wparam as u32;
        let pressed = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
        let flags = hiword(lparam as usize);
        // The right one of a pair of keys (Ctrl, Alt), or a key of the
        // block between the letters and the keypad.
        let extended = flags & KF_EXTENDED != 0;
        // The `SYS` messages go on to DefWindowProcW (None): it makes
        // Alt+F4 and Alt+Space work. Plain keys end here.
        let result = if matches!(msg, WM_SYSKEYDOWN | WM_SYSKEYUP) { None } else { Some(0) };

        // The input method took the key (its text comes through the IME
        // messages), or another program injected a character (it comes as
        // WM_CHAR): there is no key to report.
        if vk == VK_PROCESSKEY || vk == VK_PACKET {
            return result;
        }
        let mut key = None;
        if vk == VK_CONTROL && !extended && self.is_altgr_ctrl() {
            // The made-up half of AltGr. Remember AltGr at the press; the
            // flag goes away with the release of the Alt half.
            if pressed {
                self.input.altgr.set(true);
            }
            return result;
        }
        if vk == VK_MENU && extended && self.input.altgr.get() {
            key = Some(Key::Unknown(VK_RMENU));
            if !pressed {
                self.input.altgr.set(false);
            }
        }
        let key = key.unwrap_or_else(|| {
            // The character of the key without modifiers, for shortcuts.
            // Bit 31 marks a dead key (an accent); the character is in
            // the low 16 bits.
            // SAFETY: a plain lookup in the keyboard layout.
            let base = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR) } & 0xFFFF;
            key_from_vk(vk, char::from_u32(base).filter(|_| base != 0))
        });
        let repeat = pressed && flags & KF_REPEAT != 0;
        // An open menu gets the keys of the focused window.
        let window = self.shared.key_target(self.id());
        self.push(Event::Key { window, key, pressed, repeat, mods: self.modifiers() });
        result
    }

    pub(super) fn on_char(&self, msg: u32, wparam: WPARAM) -> Option<LRESULT> {
        match msg {
            // Alt+letter: no text. Without a menu bar DefWindowProcW
            // would beep, so the message ends here. Alt+Space goes on: it
            // opens the window menu.
            WM_SYSCHAR => return if wparam == ' ' as WPARAM { None } else { Some(0) },
            // A whole code point, sent by some input tools. The first
            // message asks whether we take these: yes (1).
            WM_UNICHAR => {
                if wparam == UNICODE_NOCHAR {
                    return Some(1);
                }
                self.push_char(char::from_u32(wparam as u32));
                return Some(0);
            }
            _ => {}
        }
        // WM_CHAR: one UTF-16 unit.
        let mut decoder = self.input.decoder.get();
        let c = decoder.push(wparam as u16);
        self.input.decoder.set(decoder);
        self.push_char(c);
        Some(0)
    }

    /// Sends a typed character as `Event::Text`. Control codes (Enter is
    /// `\r`, Ctrl+C is 0x03, ...) are keys, not text.
    fn push_char(&self, c: Option<char>) {
        let Some(c) = c else { return };
        let text = c.to_string();
        if is_text(&text) {
            let window = self.shared.key_target(self.id());
            self.push(Event::Text { window, text });
        }
    }

    /// Mouse messages. Windows also makes them of a finger and a pen
    /// when a pointer message is not handled: those are dropped (the
    /// pointer messages bring the fingers and pens, see `on_pointer`).
    pub(super) fn on_mouse(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let made_up = matches!(
            msg,
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP
        );
        if made_up && touch_or_pen() {
            // The X button messages want TRUE, the others 0.
            return Some(matches!(msg, WM_XBUTTONDOWN | WM_XBUTTONUP) as LRESULT);
        }
        let id = self.id();
        let input = &self.input;
        // Client coordinates in device pixels (not for the wheel messages).
        let (px, py) = (x_lparam(lparam), y_lparam(lparam));
        let (x, y) = self.to_logical(px, py);
        match msg {
            WM_MOUSEMOVE => {
                // Ask for WM_MOUSELEAVE. Not while a captured drag is
                // outside the window: the leave would come at once, again
                // and again.
                if !input.tracking.get() && self.in_client(px, py) {
                    let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd(), dwHoverTime: 0 };
                    // SAFETY: `track` is fully set.
                    input.tracking.set(unsafe { TrackMouseEvent(&mut track) } != 0);
                }
                input.hovered.set(true);
                // A locked pointer has no position (its moves come as
                // `WM_INPUT`).
                if !self.pointer_locked() {
                    self.push(Event::PointerMoved { window: id, x, y });
                }
            }
            WM_MOUSELEAVE => {
                input.tracking.set(false);
                // During a drag the app keeps the pointer; it leaves when
                // the last button goes up (below).
                if input.buttons.get() == 0 && input.hovered.replace(false) {
                    self.push(Event::PointerLeft { window: id });
                }
            }
            WM_CAPTURECHANGED => {
                // Somebody else took the mouse (Alt+Tab during a drag, a
                // system dialog). No button release will come.
                if lparam != self.hwnd() {
                    input.buttons.set(0);
                }
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                // The high word is the signed rotation: 120 per notch,
                // smaller steps from precise wheels and touchpads.
                let raw = hiword(wparam) as u16 as i16;
                let notches = raw as f32 / WHEEL_DELTA;
                // Windows does not say what sent it: whole notches come
                // from a wheel, smaller steps from a touchpad or a precise wheel.
                let source = if raw as f32 % WHEEL_DELTA == 0.0 { WheelSource::Wheel } else { WheelSource::Touchpad };
                // Vertical: positive is away from the user, which scrolls
                // content up (negative dy). Horizontal: positive is right.
                let (dx, dy) = if msg == WM_MOUSEWHEEL { (0.0, -notches * WHEEL_NOTCH_PX) } else { (notches * WHEEL_NOTCH_PX, 0.0) };
                self.push(Event::Wheel { window: id, dx, dy, mods: self.modifiers(), source });
            }
            _ => {
                let x_button = hiword(wparam);
                let (button, bit, pressed) = match msg {
                    WM_LBUTTONDOWN => (MouseButton::Left, MK_LBUTTON, true),
                    WM_LBUTTONUP => (MouseButton::Left, MK_LBUTTON, false),
                    WM_RBUTTONDOWN => (MouseButton::Right, MK_RBUTTON, true),
                    WM_RBUTTONUP => (MouseButton::Right, MK_RBUTTON, false),
                    WM_MBUTTONDOWN => (MouseButton::Middle, MK_MBUTTON, true),
                    WM_MBUTTONUP => (MouseButton::Middle, MK_MBUTTON, false),
                    WM_XBUTTONDOWN | WM_XBUTTONUP if x_button == XBUTTON1 => (MouseButton::Other(BUTTON_BACK), MK_XBUTTON1, msg == WM_XBUTTONDOWN),
                    WM_XBUTTONDOWN | WM_XBUTTONUP => (MouseButton::Other(BUTTON_FORWARD), MK_XBUTTON2, msg == WM_XBUTTONDOWN),
                    _ => return None,
                };
                let before = input.buttons.get();
                let after = if pressed { before | bit } else { before & !bit };
                input.buttons.set(after);
                // SAFETY: capture calls for our own window.
                unsafe {
                    if before == 0 && after != 0 {
                        SetCapture(self.hwnd());
                    } else if before != 0 && after == 0 && GetCapture() == self.hwnd() {
                        ReleaseCapture();
                    }
                }
                if pressed {
                    // Menus close on a press outside of them. The press
                    // itself still goes to the window under the pointer.
                    self.shared.close_popups(Some(id));
                }
                input.hovered.set(true);
                self.push(Event::PointerButton { window: id, x, y, button, pressed, mods: self.modifiers() });
                // The end of a drag that went outside the window.
                if after == 0 && !self.in_client(px, py) && input.hovered.replace(false) {
                    self.push(Event::PointerLeft { window: id });
                }
                // The X button messages want TRUE, the others 0.
                return Some(matches!(msg, WM_XBUTTONDOWN | WM_XBUTTONUP) as LRESULT);
            }
        }
        Some(0)
    }
}

impl WindowState {
    /// Pointer messages of a finger or a pen: [`Event::Pointer`] with the
    /// pointer's own id (see `win_pointer.rs`). `None` for the mouse and
    /// a touchpad: `DefWindowProc` makes mouse messages of them.
    pub(super) fn on_pointer(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        let pointer = pointer_id(wparam);
        let mut touches = self.input.touches.borrow_mut();
        let down_kind = touches.kind(pointer);
        if msg == WM_POINTERCAPTURECHANGED {
            // Another window took the pointer. Its lParam is no position,
            // and the pointer may be gone already: one that is down here
            // ends where it was.
            let event = touches.up(pointer, None, true, self.modifiers());
            drop(touches);
            if let Some(event) = event {
                self.push_pointer(event);
            }
            return down_kind.map(|_| 0);
        }
        let mut pointer_type = 0u32;
        // SAFETY: a valid out pointer. It fails for a pointer that ended.
        let kind = if unsafe { GetPointerType(pointer, &mut pointer_type) } != 0 { pointer_kind(pointer_type) } else { down_kind };
        let kind = kind?;
        // The position is in screen pixels (device pixels: the process is
        // DPI aware).
        let mut p = POINT { x: x_lparam(lparam), y: y_lparam(lparam) };
        // SAFETY: our window, a valid point.
        unsafe { ScreenToClient(self.hwnd(), &mut p) };
        let (x, y) = self.to_logical(p.x, p.y);
        let event = win_pointer::translate(&mut touches, self.id(), msg, wparam, Some(kind), x, y, self.modifiers());
        drop(touches);
        if msg == WM_POINTERDOWN {
            // Menus close on a press outside of them. The press itself
            // still goes to the window under the finger.
            self.shared.close_popups(Some(self.id()));
        }
        if let Some(event) = event {
            self.push_pointer(event);
        }
        // handled: Windows makes no mouse message of it
        Some(0)
    }
}

/// True when the mouse message being handled was made by Windows of a
/// touch or a pen: it marks those with a signature in the message's
/// extra info (`MI_WP_SIGNATURE`: 0xFF515700 in the high 24 bits).
fn touch_or_pen() -> bool {
    // SAFETY: no arguments; it reads the extra info of this thread's last message.
    let extra = unsafe { GetMessageExtraInfo() } as u32;
    extra & 0xFFFF_FF00 == 0xFF51_5700
}
