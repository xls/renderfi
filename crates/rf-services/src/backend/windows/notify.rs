//! Windows notifications: a tray icon balloon (`Shell_NotifyIconW`).
//!
//! On Windows 10 and 11 a balloon shows as a toast in the corner and goes
//! to the action center. A thread owns a hidden message-only window that
//! gets the icon's messages (balloon clicked, timed out, closed). The icon
//! is added for a notification and removed when it goes. Only one
//! balloon shows at a time: a new one replaces the last.
//!
//! Limits: no buttons (`Notification::actions` is ignored; a click gives
//! the action `"default"`), and the icon is the program's first icon.
//!
//! TODO: real toast notifications (`Windows.UI.Notifications`) with
//! buttons, images and a history. They need:
//! - an AppUserModelID for the process (`SetCurrentProcessExplicitAppUserModelID`)
//!   and a Start menu shortcut with the same ID (or an MSIX package);
//! - WinRT: `RoInitialize`, `RoGetActivationFactory` for
//!   `ToastNotificationManager`, the toast XML in an `XmlDocument`,
//!   `CreateToastNotifierWithId`, and an activation handler
//!   (`INotificationActivationCallback`, a registered COM server CLSID) to
//!   get clicks when the app was not running. All by hand-declared
//!   vtables, as the dialogs do.

use super::ffi::*;
use crate::{Event, Handle, Notification, RequestId};
use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, mpsc};

/// Messages: `WM_APP` = commands are waiting; `WM_APP + 1` = the icon.
const WAKE: u32 = WM_APP;
const ICON: u32 = WM_APP + 1;

enum Cmd {
    Show(RequestId, Box<Notification>),
    Close(RequestId),
}

pub(super) struct Tray {
    tx: mpsc::Sender<Cmd>,
    /// The window, once the thread made it (0 before).
    hwnd: Arc<AtomicIsize>,
}

impl Tray {
    pub(super) fn start(app_name: &str, handle: Handle) -> Tray {
        let (tx, rx) = mpsc::channel();
        let hwnd = Arc::new(AtomicIsize::new(0));
        let (name, h) = (app_name.to_string(), hwnd.clone());
        let started = std::thread::Builder::new().name("rf-services-tray".into()).spawn(move || run(name, handle, rx, h));
        if let Err(e) = started {
            eprintln!("rf-services: cannot start a thread: {e}");
        }
        Tray { tx, hwnd }
    }

    fn send(&self, c: Cmd) {
        if self.tx.send(c).is_ok() {
            // before the window exists the thread reads the queue anyway
            let hwnd = self.hwnd.load(Ordering::SeqCst);
            if hwnd != 0 {
                // SAFETY: a window of the tray thread; posting is thread safe.
                unsafe { PostMessageW(hwnd, WAKE, 0, 0) };
            }
        }
    }

    pub(super) fn notify(&self, id: RequestId, n: &Notification) {
        self.send(Cmd::Show(id, Box::new(n.clone())));
    }

    pub(super) fn close(&self, id: RequestId) {
        self.send(Cmd::Close(id));
    }
}

/// The tray thread's state; its window procedure reaches it here.
struct State {
    hwnd: HWND,
    app_name: String,
    handle: Handle,
    rx: mpsc::Receiver<Cmd>,
    /// The notification the icon shows now.
    shown: Option<RequestId>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn run(app_name: String, handle: Handle, rx: mpsc::Receiver<Cmd>, shared: Arc<AtomicIsize>) {
    let class = wide("rf-services-tray");
    // SAFETY: plain Win32 calls with valid arguments; the class name lives
    // for the whole thread.
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: window_proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: 0,
            hCursor: 0,
            hbrBackground: 0,
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, 0, instance, std::ptr::null_mut());
        if hwnd == 0 {
            for c in rx.try_iter() {
                if let Cmd::Show(id, _) = c {
                    handle.failed(id, "cannot create the tray window");
                }
            }
            return;
        }
        STATE.with(|s| *s.borrow_mut() = Some(State { hwnd, app_name, handle, rx, shown: None }));
        // store the window first, then read the queue: no command is missed
        shared.store(hwnd, Ordering::SeqCst);
        commands();
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    match msg {
        // a message sent while we handle another one: handle it later
        WAKE | ICON if STATE.with(|s| s.try_borrow_mut().is_err()) => {
            // SAFETY: our own window
            unsafe { PostMessageW(hwnd, msg, wparam, lparam) };
        }
        WAKE => commands(),
        // NOTIFYICON_VERSION_4: the event is the low word of lparam
        ICON => match (lparam as u32) & 0xFFFF {
            NIN_BALLOONUSERCLICK => gone(true),
            NIN_BALLOONTIMEOUT | NIN_BALLOONHIDE => gone(false),
            _ => {}
        },
        // SAFETY: the default handling for all other messages.
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    0
}

/// The icon data with the fields every call needs.
fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    // SAFETY: a plain C struct; all zero is valid.
    let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d
}

/// Handles the queued commands.
fn commands() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(st) = s.as_mut() else { return };
        while let Ok(c) = st.rx.try_recv() {
            match c {
                Cmd::Show(id, n) => show(st, id, &n),
                Cmd::Close(id) if st.shown == Some(id) => remove(st),
                Cmd::Close(_) => {}
            }
        }
    });
}

fn show(st: &mut State, id: RequestId, n: &Notification) {
    let mut d = icon_data(st.hwnd);
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_INFO;
    d.uCallbackMessage = ICON;
    // SAFETY: the program's first icon, else the standard one
    d.hIcon = unsafe {
        match LoadIconW(GetModuleHandleW(std::ptr::null()), 1 as PCWSTR) {
            0 => LoadIconW(0, IDI_APPLICATION as PCWSTR),
            i => i,
        }
    };
    copy_wide(&mut d.szTip, &st.app_name);
    copy_wide(&mut d.szInfoTitle, &n.title);
    copy_wide(&mut d.szInfo, if n.body.is_empty() { " " } else { &n.body });
    d.dwInfoFlags = NIIF_INFO;
    if let Some(old) = st.shown.take() {
        st.handle.send(Event::NotificationClosed { request: old });
        // SAFETY: valid icon data
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &mut d) };
    } else {
        // SAFETY: valid icon data
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &mut d) } != 0;
        if !added {
            st.handle.failed(id, "Shell_NotifyIcon failed");
            return;
        }
        d.uVersion = NOTIFYICON_VERSION_4;
        // SAFETY: valid icon data
        unsafe { Shell_NotifyIconW(NIM_SETVERSION, &mut d) };
    }
    st.shown = Some(id);
}

/// Takes the icon away and says the notification is gone.
fn remove(st: &mut State) {
    let mut d = icon_data(st.hwnd);
    // SAFETY: valid icon data
    unsafe { Shell_NotifyIconW(NIM_DELETE, &mut d) };
    if let Some(id) = st.shown.take() {
        st.handle.send(Event::NotificationClosed { request: id });
    }
}

/// The balloon went: clicked, or timed out / closed.
fn gone(clicked: bool) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(st) = s.as_mut() else { return };
        if clicked && let Some(id) = st.shown {
            st.handle.send(Event::NotificationAction { request: id, action: "default".into() });
        }
        remove(st);
    });
}
