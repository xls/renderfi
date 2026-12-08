//! Apps and windows from C (spec: "Apps and windows"): rf-app behind the
//! C API. Nothing here draws, routes input or keeps time by itself:
//!
//! - a window is an `rf_app::AppWindow` that shows the `Ui` of a context
//!   ([`CtxUi`] is its `WindowUi`: input goes through rf-widgets when they
//!   are on, and after each update the widgets follow and the actions the
//!   update made are queued, as in `rfUpdate`);
//! - the loop waits as long as the windows allow (`AppWindow::timeout`,
//!   `rf_app::auto_close`) in
//!   `Platform::wait_events`, so an idle app uses no CPU;
//! - frames follow the display: each window's `rf_app::FrameClock` (in
//!   `AppWindow::draw`) makes one frame per display frame, with the UI
//!   clock at the time the frame is on the screen, in `rfRun` and in a
//!   loop of `rfPollEvents` and `rfRenderWindow` alike. No timer runs
//!   while something animates. `RF_RENDER_THREAD=1` and `RF_PRESENT_MODE`
//!   work as in every rf-app window (`rf_app::AppOptions`);
//! - the screen reader bridge, the desktop services, the clipboard
//!   (`rf_app::ClipboardHost` in each `AppWindow`: copy and paste in text
//!   fields and the code editor need no app code) and the
//!   developer tools (`rfInstallTools`: add-ins of a context's `Ui`, which
//!   `AppWindow` serves by itself) are rf-app's.
//!
//! What is the C API's own: window events become `RfAppEvent`s, input
//! actions go to the queue of the window's context (`rfNextAction`), and
//! the frame callback of `rfRun`. Lifecycle events
//! (`RF_APP_EVENT_LIFECYCLE`) go to the app and to the windows they are
//! for (an app-wide one to every window), so the windows stop drawing
//! while hidden. The saved state (`rfOpenSavedState`) is an
//! `rf_app::SavedState`: windows with a `stateKey` restore from it and are
//! followed by it.
//!
//! Threads: everything runs on the app's owner thread. While the app hands
//! events to windows or draws them (`busy`), engine callbacks may run C
//! code; app and window functions called from there return
//! RF_ERROR_BUSY, so a window is never changed while it is in use. The
//! context of the window is marked busy for the same time, so that code
//! gets RF_ERROR_BUSY from the context's owner functions too.
//!
//! Destroy calls are the exception: they never fail. `rfDestroyApp`,
//! `rfDestroyWindow` and `rfDestroyContext` for an object that is in use
//! (from the frame callback of `rfRun`, from an engine callback) wait
//! until the function that uses the object returns (defer.rs).
//!
//! A panic that is caught at the boundary leaves no mark behind: `busy`
//! and the other "in use" marks are taken off by guards (`AppBusy`,
//! `Busy`, `Reset`), and a window that was taken out for a call is put
//! back.

use crate::generated::*;
use crate::defer::{self, Dead};
use crate::native::Busy;
use crate::{CContext, after_update, before_update, ctx_ref, fail, guard, guard_or, str_arg, ui_input, version_supported, version_text};
use renderfi::{Action, Input, Ui};
use rf_app::{AppWindow, Renderer, WindowUi, rf_access, rf_services};
use rf_platform as pf;
use std::cell::{Cell, UnsafeCell};
use std::collections::VecDeque;
use std::ffi::c_char;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::ThreadId;
use std::time::Duration;
use renderfi::time::Instant;

const APP_MAGIC: u64 = 0x7266_6170_7030_3031; // "rfapp001"
const WINDOW_MAGIC: u64 = 0x7266_7769_6e30_3031; // "rfwin001"

/// The `WindowUi` of a window: the `Ui` of its context. The context lives
/// longer than the window (destroying it closes the window first).
pub(crate) struct CtxUi(*const CContext);

impl CtxUi {
    fn ctx(&self) -> &CContext {
        // SAFETY: see the type; owner thread only.
        unsafe { &*self.0 }
    }
}

impl WindowUi for CtxUi {
    fn ui(&self) -> &Ui {
        // SAFETY: owner thread; the app is busy, so no C call holds the Ui now.
        unsafe { &*self.ctx().ui.get() }
    }
    fn ui_mut(&mut self) -> &mut Ui {
        // SAFETY: as above.
        unsafe { self.ctx().ui() }
    }
    fn input(&mut self, input: Input) -> Vec<Action> {
        let c = self.ctx();
        // SAFETY: as above.
        ui_input(c, unsafe { c.ui() }, input)
    }
    fn after_update(&mut self) -> bool {
        let c = self.ctx();
        // SAFETY: as above.
        after_update(c, unsafe { c.ui() })
    }
    fn timeout(&self) -> Option<Duration> {
        // SAFETY: owner thread.
        let widgets = unsafe { &*self.ctx().widgets.get() };
        // tooltips and toasts of the widgets, and the timers (rfSetTimer)
        let widget_wake = widgets.as_ref().and_then(|w| w.wake_at());
        let at = [widget_wake, crate::owner::plugins(self.ctx()).next_timer()].into_iter().flatten().min_by(f64::total_cmp)?;
        Some(Duration::from_secs_f64((at - self.ui().now()).max(0.0)))
    }
}

/// An app event with its text, kept until the next `rfNextAppEvent`.
struct AppEvent {
    ty: RfAppEventType,
    window: RfWindow,
    size: (u32, u32),
    scale: f32,
    pos: (f32, f32),
    focused: bool,
    appearance: pf::Appearance,
    request: u64,
    text: String,
    lifecycle: RfLifecycle,
    /// RF_APP_EVENT_PASSWORD_CHOSEN: the password; RF_APP_EVENT_BIOMETRIC:
    /// the secret (zeroed when the event is dropped).
    secret: rf_services::Secret,
    /// RF_APP_EVENT_BIOMETRIC: the result, the biometry, saved.
    biometric: (RfBiometricResult, RfBiometry, bool),
}

impl AppEvent {
    fn new(ty: RfAppEventType, window: RfWindow) -> AppEvent {
        AppEvent { ty, window, size: (0, 0), scale: 0.0, pos: (0.0, 0.0), focused: false, appearance: pf::Appearance::default(), request: 0, text: String::new(), lifecycle: 0, secret: rf_services::Secret::default(), biometric: (0, RF_BIOMETRY_NONE, false) }
    }
    fn text(mut self, text: String) -> AppEvent {
        self.text = text;
        self
    }
}

/// The app's state. Owner thread only.
struct AppState {
    /// Declared first: windows close before the platform does.
    windows: Vec<*mut CWindow>,
    events: VecDeque<AppEvent>,
    last_event: Option<AppEvent>,
    access: rf_access::Bridge,
    services: rf_services::Services,
    appearance: pf::Appearance,
    /// The CPU renderer was asked for.
    cpu: bool,
    app_id: String,
    /// `RF_AUTOCLOSE_MS`: when the app ends by itself.
    close_at: Option<Instant>,
    /// Inside the frame callback of rfRun.
    in_frame: bool,
    /// rfOpenSavedState: window places and the app's values.
    saved: Option<rf_app::SavedState>,
    /// The text of the last rfGetSavedValue.
    saved_value: String,
    platform: pf::Platform,
}

pub(crate) struct CApp {
    magic: u64,
    owner: ThreadId,
    /// rfWakeApp, from any thread.
    waker: pf::Waker,
    /// rfQuit, from any thread.
    quit: AtomicBool,
    /// Events are being handed to windows, or a window draws: C code may
    /// run from engine callbacks, and must not change windows now.
    busy: Cell<bool>,
    /// rfRun is on the stack.
    in_run: Cell<bool>,
    /// rfDestroyApp was called. While the app is in use the destroy waits
    /// (defer.rs); rfRun returns as soon as it can.
    dying: Cell<bool>,
    state: UnsafeCell<AppState>,
}

/// Marks the app busy while it lives. Taken off on every way out, also a
/// panic: a caught panic must not leave the app busy for ever.
struct AppBusy<'a>(&'a Cell<bool>);

impl<'a> AppBusy<'a> {
    fn enter(a: &'a CApp) -> AppBusy<'a> {
        a.busy.set(true);
        AppBusy(&a.busy)
    }
}

impl Drop for AppBusy<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// Sets a flag back to false on every way out.
struct Reset<'a>(&'a Cell<bool>);

impl Drop for Reset<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

// Other threads only read `magic` and use `waker` and `quit`.
unsafe impl Sync for CApp {}
unsafe impl Send for CApp {}

impl CApp {
    /// Owner thread only, and never while another borrow is alive (C calls
    /// are refused while `busy`, and the frame callback runs with no
    /// borrow held).
    #[allow(clippy::mut_from_ref)]
    fn st(&self) -> &mut AppState {
        // SAFETY: see above.
        unsafe { &mut *self.state.get() }
    }
    /// Does a library function on the stack work with the app now?
    pub(crate) fn in_use(&self) -> bool {
        self.busy.get() || self.in_run.get()
    }
}

pub(crate) struct CWindow {
    magic: u64,
    app: *const CApp,
    id: pf::WindowId,
    /// The context it shows; null once that was destroyed.
    ctx: *const CContext,
    /// None once the context was destroyed (the window closed).
    win: Option<AppWindow<CtxUi>>,
    quit_on_close: bool,
    accept_files: bool,
    /// rfRequestClipboardText calls not answered yet.
    pastes: u32,
    /// The scale of the last `Resized`.
    scale: f32,
    /// The drag over the window offers files.
    files_offered: bool,
    /// The window (not a node) takes the drag: a drop is a FILE_DROP.
    file_drag: bool,
    /// rfDestroyWindow was called while the app was busy: the destroy waits (defer.rs).
    dying: bool,
    /// `RfWindowCreateInfo::stateKey`: its name in the saved state.
    state_key: Option<String>,
}

impl CWindow {
    /// Does a library function on the stack work with the window now? (The
    /// app hands out events or draws; that can be this window.)
    pub(crate) fn in_use(&self) -> bool {
        // SAFETY: the window's app lives longer than the window.
        unsafe { (*self.app).busy.get() }
    }
}

/// Run `f` with the GPU render targets of the window that shows `c`. None
/// when no window shows it, its renderer is the CPU one, or the app is
/// busy (handing out events or drawing). Owner thread only.
pub(crate) fn with_targets<R>(c: &CContext, f: impl FnOnce(&mut rf_app::Targets) -> R) -> Option<R> {
    // SAFETY: a window clears this pointer before it goes away.
    let w = unsafe { c.window.get().as_mut() }?;
    // SAFETY: the window's app lives longer than the window.
    if unsafe { (*w.app).busy.get() } {
        return None;
    }
    let mut targets = w.win.as_mut()?.renderer.targets()?;
    Some(f(&mut targets))
}

/// The app of an app handle: owner thread, not busy.
unsafe fn app_ref<'a>(app: RfApp) -> Result<&'a CApp, RfResult> {
    // SAFETY: a handle from rfCreateApp (the magic catches some misuse).
    let a = unsafe { (app as *const CApp).as_ref() }.filter(|a| a.magic == APP_MAGIC).ok_or(RF_ERROR_INVALID_HANDLE)?;
    if std::thread::current().id() != a.owner {
        return Err(fail(RF_ERROR_WRONG_THREAD, "app and window functions must be called on the thread that made the app"));
    }
    if a.busy.get() {
        return Err(fail(RF_ERROR_BUSY, "called from inside an engine callback while the app hands out events or draws"));
    }
    Ok(a)
}

/// The window of a window handle, with its app (owner thread, not busy).
unsafe fn window_ref<'a>(window: RfWindow) -> Result<(&'a CApp, &'a mut CWindow), RfResult> {
    // SAFETY: a handle from rfCreateWindow.
    let w = unsafe { (window as *mut CWindow).as_mut() }.filter(|w| w.magic == WINDOW_MAGIC).ok_or(RF_ERROR_INVALID_HANDLE)?;
    let a = unsafe { app_ref(w.app as RfApp) }?;
    Ok((a, w))
}

/// A window that is still open (its context lives).
unsafe fn open_window<'a>(window: RfWindow) -> Result<(&'a CApp, &'a mut CWindow), RfResult> {
    let (a, w) = unsafe { window_ref(window) }?;
    if w.win.is_none() {
        return Err(fail(RF_ERROR_INVALID_HANDLE, "the window closed: its context was destroyed"));
    }
    Ok((a, w))
}

/// Run `f` with an open window.
fn with_window(window: RfWindow, f: impl FnOnce(&mut AppWindow<CtxUi>, &mut CWindow) -> RfResult) -> RfResult {
    /// Puts the platform window back on every way out, also a panic.
    struct Back(*mut CWindow, Option<AppWindow<CtxUi>>);
    impl Drop for Back {
        fn drop(&mut self) {
            // SAFETY: the handle outlives the call (destroy calls wait or are refused).
            unsafe { (*self.0).win = self.1.take() };
        }
    }
    guard(|| match unsafe { open_window(window) } {
        Ok((_, w)) => {
            let wp: *mut CWindow = w;
            // SAFETY: `wp` is the window of the handle; one reference at a time.
            let mut back = Back(wp, unsafe { (*wp).win.take() });
            f(back.1.as_mut().expect("open"), unsafe { &mut *wp })
        }
        Err(r) => r,
    })
}

/// The material of a C enum value. `None`: not a value of the enum.
fn material_of(material: RfWindowMaterial) -> Option<pf::Material> {
    usize::try_from(material).ok().and_then(|i| pf::Material::ALL.get(i).copied())
}

fn text_of(p: *const c_char, n: usize) -> Option<String> {
    unsafe { str_arg(p, n) }.map(str::to_string)
}

// ---- the app ---------------------------------------------------------------

/// True on the main thread of the process. AppKit runs only there.
#[cfg(target_os = "macos")]
fn main_thread() -> bool {
    unsafe extern "C" {
        fn pthread_main_np() -> i32;
    }
    // SAFETY: no arguments, no state.
    unsafe { pthread_main_np() != 0 }
}

#[cfg(not(target_os = "macos"))]
fn main_thread() -> bool {
    true
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateApp(pCreateInfo: *const RfAppCreateInfo, pApp: *mut RfApp) -> RfResult {
    guard(|| {
        let (Some(info), false) = (unsafe { pCreateInfo.as_ref() }, pApp.is_null()) else { return RF_ERROR_INVALID_ARGUMENT };
        if info.sType != RF_STRUCTURE_TYPE_APP_CREATE_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateApp: sType must be RF_STRUCTURE_TYPE_APP_CREATE_INFO");
        }
        if !version_supported(info.apiVersion) {
            return fail(RF_ERROR_INCOMPATIBLE_VERSION, format!("rfCreateApp: this library is version {}, not compatible with {}", version_text(RF_HEADER_VERSION), version_text(info.apiVersion)));
        }
        if info.renderer == RF_RENDERER_PREFERENCE_CPU && !rf_render::CPU_RENDERER {
            return fail(RF_ERROR_FEATURE_NOT_PRESENT, "rfCreateApp: RF_RENDERER_PREFERENCE_CPU, but this library has no CPU renderer (feature cpu-renderer)");
        }
        let headless = info.flags & RF_APP_HEADLESS_BIT != 0;
        if !headless && !main_thread() {
            return fail(RF_ERROR_WRONG_THREAD, "rfCreateApp: on macOS the app must be made (and run) on the main thread");
        }
        let (Some(name), Some(id)) = (text_of(info.name, info.nameLength), text_of(info.id, info.idLength)) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateApp: name and id must be UTF-8");
        };
        let app_id = if id.is_empty() { "renderfi".to_string() } else { id };
        let platform = if headless {
            pf::Platform::headless()
        } else {
            match pf::Platform::new() {
                Ok(p) => p,
                Err(e) => return fail(RF_ERROR_IO, format!("rfCreateApp: no window system: {e}")),
            }
        };
        let state = AppState {
            windows: Vec::new(),
            events: VecDeque::new(),
            last_event: None,
            access: rf_app::accessibility(&platform, &name),
            services: rf_app::services(&platform, rf_services::Options::new(&app_id, &name)),
            appearance: platform.appearance(),
            cpu: info.renderer == RF_RENDERER_PREFERENCE_CPU,
            app_id,
            close_at: rf_app::auto_close().map(|d| Instant::now() + d),
            in_frame: false,
            saved: None,
            saved_value: String::new(),
            platform,
        };
        let app = Box::new(CApp {
            magic: APP_MAGIC,
            owner: std::thread::current().id(),
            waker: state.platform.waker(),
            quit: AtomicBool::new(false),
            busy: Cell::new(false),
            in_run: Cell::new(false),
            dying: Cell::new(false),
            state: UnsafeCell::new(state),
        });
        unsafe { *pApp = Box::into_raw(app) as RfApp };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDestroyApp(app: RfApp) {
    let _ = guard(|| {
        // SAFETY: a handle from rfCreateApp (the magic catches some misuse).
        let a = unsafe { (app as *const CApp).as_ref() };
        let Some(a) = a.filter(|a| a.magic == APP_MAGIC) else { return RF_ERROR_INVALID_HANDLE };
        if std::thread::current().id() != a.owner {
            return fail(RF_ERROR_WRONG_THREAD, "rfDestroyApp: only on the thread that made the app");
        }
        if a.dying.replace(true) {
            return RF_SUCCESS; // asked for already: it is on its way
        }
        let p = app as *mut CApp;
        if a.in_use() {
            // Called from the frame callback of rfRun or from an engine
            // callback: a function on the stack still works with the app.
            // rfRun returns as soon as it can, and the app is destroyed
            // when that function returns.
            a.quit.store(true, Ordering::Relaxed);
            defer::later(Dead::App(p));
            return RF_SUCCESS;
        }
        // SAFETY: made by rfCreateApp, on its owner thread, not in use.
        unsafe { destroy_app(p) };
        RF_SUCCESS
    });
}

/// Free an app with its windows. Owner thread; nothing on the stack uses it.
pub(crate) unsafe fn destroy_app(p: *mut CApp) {
    // SAFETY: see the caller.
    let a = unsafe { &*p };
    for w in a.st().windows.clone() {
        destroy_window(a, w);
    }
    // SAFETY: made by rfCreateApp; no window points at it any more.
    unsafe {
        (*p).magic = 0;
        drop(Box::from_raw(p));
    }
}

#[cfg(feature = "widgets")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfEnableWidgets(context: RfContext) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { crate::owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let widgets = unsafe { &mut *c.widgets.get() };
        if widgets.is_some() {
            return RF_SUCCESS;
        }
        let enable = |ui: &mut Ui| -> Result<rf_widgets::Widgets, renderfi::Error> {
            // every widget group: docking (rfDockAttach) and
            // the code editor too (unless rfCodeEditorRegister made it already)
            let widgets = rf_widgets::Widgets::install(ui, &rf_widgets::WidgetsInfo::default())?;
            // the node graph: its types, its look and the hook that does its edits
            #[cfg(feature = "node-graph")]
            rf_nodegraph::install(ui)?;
            // the look Rust apps get: the default look and the default skin
            // (theme colors, the dock's tabs, handles and drag preview)
            rf_widgets::skin::set(ui, rf_widgets::skin::Skin::Default).map_err(|_| renderfi::Error::InvalidArgument("the widgets' stylesheet does not parse"))?;
            Ok(widgets)
        };
        match enable(ui) {
            Ok(w) => {
                *widgets = Some(Box::new(w));
                RF_SUCCESS
            }
            Err(e) => fail(crate::err(&e), format!("rfEnableWidgets: {e}")),
        }
    })
}

#[cfg(feature = "tools")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfInstallTools(context: RfContext, pInfo: *const RfToolsInfo) -> RfResult {
    guard(|| {
        use rf_app::tools::{Protocol, Tools};
        let (_, ui) = match unsafe { crate::owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        // SAFETY: NULL or a struct the caller filled
        let info = unsafe { pInfo.as_ref() };
        if info.is_some_and(|i| i.sType != RF_STRUCTURE_TYPE_TOOLS_INFO) {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfInstallTools: pInfo->sType must be RF_STRUCTURE_TYPE_TOOLS_INFO");
        }
        let flags = info.map_or(0, |i| i.flags);
        let all = flags == 0;
        let protocol = match info.map_or(RF_INSPECT_PROTOCOL_LOCAL_ONLY, |i| i.protocol) {
            RF_INSPECT_PROTOCOL_LOCAL_ONLY => Protocol::LocalOnly,
            RF_INSPECT_PROTOCOL_OFF => Protocol::Off,
            RF_INSPECT_PROTOCOL_LOCAL_ONLY_IN_RELEASE => Protocol::LocalOnlyInRelease,
            _ => return fail(RF_ERROR_INVALID_ARGUMENT, "rfInstallTools: unknown protocol"),
        };
        let Some(name) = info.map_or(Some(""), |i| unsafe { str_arg(i.appName, i.appNameLength) }) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfInstallTools: appName must be UTF-8");
        };
        let on = |bit| all || flags & bit != 0;
        let tools = Tools { profiler: on(RF_TOOL_PROFILER_BIT), inspector: on(RF_TOOL_INSPECTOR_BIT), editor: on(RF_TOOL_EDITOR_BIT), protocol };
        rf_app::tools::install_with(ui, tools);
        if !name.is_empty() {
            rf_app::tools::set_app_name(ui, name);
        }
        RF_SUCCESS
    })
}

/// The UI of a context whose widgets are on, or the error to return.
#[cfg(feature = "widgets")]
unsafe fn widgets_ui<'a>(context: RfContext, what: &str) -> Result<&'a mut Ui, RfResult> {
    let (c, ui) = unsafe { crate::owner_ui(context) }?;
    if unsafe { &*c.widgets.get() }.is_none() {
        return Err(fail(RF_ERROR_INVALID_ARGUMENT, format!("{what}: call rfEnableWidgets first")));
    }
    Ok(ui)
}

#[cfg(feature = "widgets")]
fn skin_result(what: &str, r: Result<(), Vec<renderfi::Diagnostic>>) -> RfResult {
    match r {
        Ok(()) => RF_SUCCESS,
        Err(problems) => {
            let text: Vec<String> = problems.iter().map(|p| p.to_string()).collect();
            fail(RF_ERROR_PARSE, format!("{what}: {}", text.join("; ")))
        }
    }
}

#[cfg(feature = "widgets")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetSkin(context: RfContext, skin: RfSkin) -> RfResult {
    guard(|| {
        use rf_widgets::skin::Skin;
        let ui = match unsafe { widgets_ui(context, "rfSetSkin") } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let skin = match skin {
            RF_SKIN_DEFAULT => Skin::Default,
            RF_SKIN_HARBOR => Skin::Harbor,
            RF_SKIN_MONO => Skin::Mono,
            RF_SKIN_SLATE => Skin::Slate,
            RF_SKIN_PLATFORM => Skin::platform(),
            RF_SKIN_TOKYO => Skin::Tokyo,
            RF_SKIN_LIQUID_GLASS => Skin::LiquidGlass,
            _ => return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetSkin: unknown skin"),
        };
        skin_result("rfSetSkin", rf_widgets::skin::set(ui, skin))
    })
}

#[cfg(feature = "widgets")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetSkinCss(context: RfContext, css: *const c_char, cssLength: usize) -> RfResult {
    guard(|| {
        let ui = match unsafe { widgets_ui(context, "rfSetSkinCss") } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(css) = (unsafe { crate::str_arg(css, cssLength) }) else { return crate::bad_text("css") };
        skin_result("rfSetSkinCss", rf_widgets::skin::set_css(ui, css))
    })
}

#[cfg(feature = "widgets")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetSkinScheme(context: RfContext, scheme: RfSkinScheme) -> RfResult {
    guard(|| {
        use rf_widgets::skin::Scheme;
        let ui = match unsafe { widgets_ui(context, "rfSetSkinScheme") } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let scheme = match scheme {
            RF_SKIN_SCHEME_DARK => Scheme::Dark,
            RF_SKIN_SCHEME_LIGHT => Scheme::Light,
            _ => return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetSkinScheme: scheme must be RF_SKIN_SCHEME_DARK or RF_SKIN_SCHEME_LIGHT"),
        };
        if ui.context().root().is_none() {
            return RF_EMPTY;
        }
        rf_widgets::skin::set_scheme(ui, scheme);
        RF_SUCCESS
    })
}

#[cfg(feature = "widgets")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetSkinSetting(context: RfContext, setting: RfSkinSetting, value: f32) -> RfResult {
    guard(|| {
        use rf_widgets::skin::Setting;
        let ui = match unsafe { widgets_ui(context, "rfSetSkinSetting") } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let setting = match setting {
            RF_SKIN_SETTING_GLASS_CLARITY => Setting::GlassClarity,
            RF_SKIN_SETTING_GLASS_VARIANT => Setting::GlassVariant,
            _ => return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetSkinSetting: setting must be RF_SKIN_SETTING_GLASS_CLARITY or RF_SKIN_SETTING_GLASS_VARIANT"),
        };
        if !value.is_finite() {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetSkinSetting: value is not a finite number");
        }
        if !rf_widgets::skin::set_setting(ui, setting, value) {
            return RF_EMPTY;
        }
        RF_SUCCESS
    })
}

// ---- windows -----------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateWindow(app: RfApp, pCreateInfo: *const RfWindowCreateInfo, pWindow: *mut RfWindow) -> RfResult {
    guard(|| {
        let a = match unsafe { app_ref(app) } {
            Ok(a) => a,
            Err(r) => return r,
        };
        let (Some(info), false) = (unsafe { pCreateInfo.as_ref() }, pWindow.is_null()) else { return RF_ERROR_INVALID_ARGUMENT };
        if info.sType != RF_STRUCTURE_TYPE_WINDOW_CREATE_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateWindow: sType must be RF_STRUCTURE_TYPE_WINDOW_CREATE_INFO");
        }
        let Some(c) = (unsafe { ctx_ref(info.context) }) else { return fail(RF_ERROR_INVALID_HANDLE, "rfCreateWindow: no context") };
        if c.owner != a.owner {
            return fail(RF_ERROR_WRONG_THREAD, "rfCreateWindow: the context must be owned by the app's thread");
        }
        if c.is_busy() {
            return crate::busy();
        }
        if !c.window.get().is_null() {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateWindow: a window shows this context already (one window per context)");
        }
        let Some(title) = text_of(info.title, info.titleLength) else { return RF_ERROR_INVALID_ARGUMENT };
        let st = a.st();
        let popup = match unsafe { (info.parent as *const CWindow).as_ref() } {
            None => None,
            Some(p) if p.magic == WINDOW_MAGIC && p.win.is_some() => {
                let r = &info.anchor;
                Some(pf::Popup { parent: p.id, anchor: (r.x as i32, r.y as i32, r.width.max(0.0) as u32, r.height.max(0.0) as u32), grab: info.grab != 0 })
            }
            Some(_) => return fail(RF_ERROR_INVALID_HANDLE, "rfCreateWindow: the parent window is closed"),
        };
        let Some(material) = material_of(info.material) else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateWindow: material is not a value of RfWindowMaterial") };
        let Some(state_key) = text_of(info.stateKey, info.stateKeyLength) else { return crate::bad_text("stateKey") };
        let state_key = Some(state_key).filter(|k| !k.is_empty() && popup.is_none());
        let size = |v: u32, default: u32| if v == 0 { default } else { v };
        let mut desc = pf::WindowDesc {
            title,
            width: size(info.width, 800),
            height: size(info.height, 600),
            resizable: info.resizable != 0,
            app_id: st.app_id.clone(),
            popup,
            position: None,
            min_size: (info.minWidth > 0 || info.minHeight > 0).then_some((info.minWidth.max(1), info.minHeight.max(1))),
            decorations: info.decorations != 0,
            transparent: info.transparent != 0,
            material,
            fullscreen: info.fullscreen != 0,
        };
        // a kept window opens where it was (on a screen that is there now)
        let placement = match (&st.saved, &state_key) {
            (Some(saved), Some(key)) => saved.restore_window(key, &mut desc, &st.platform.monitors()),
            _ => None,
        };
        let mut window = match st.platform.create_window(&desc) {
            Ok(w) => w,
            Err(e) => return fail(RF_ERROR_IO, format!("rfCreateWindow: {e}")),
        };
        if let Some(p) = &placement {
            rf_app::SavedState::apply_window(p, &mut window);
        }
        // one GPU device for all windows: share the first window's
        let share = st.windows.iter().find_map(|w| unsafe { (**w).win.as_ref() }.map(|w| &w.renderer)).filter(|r| r.is_gpu());
        let renderer = match (st.cpu, share) {
            (true, _) => Renderer::cpu(),
            (false, Some(r)) => r.for_window(&window),
            (false, None) => Renderer::new(&window),
        };
        let mut aw = AppWindow::with_renderer(&st.platform, window, renderer, &desc, CtxUi(c));
        // asset files that arrive (and image decodes) wake the loop
        rf_app::wake_on_assets(aw.ui.ui_mut(), &st.platform);
        let id = aw.id();
        let scale = aw.window.scale();
        let w = Box::into_raw(Box::new(CWindow {
            magic: WINDOW_MAGIC,
            app: a,
            id,
            ctx: c,
            win: Some(aw),
            quit_on_close: info.quitOnClose != 0,
            accept_files: info.acceptFileDrops != 0,
            pastes: 0,
            scale,
            files_offered: false,
            file_drag: false,
            dying: false,
            state_key,
        }));
        st.windows.push(w);
        c.window.set(w);
        unsafe { *pWindow = w as RfWindow };
        RF_SUCCESS
    })
}

/// Close a window and free it. The app's events that name the window go
/// too: the app must never get the handle of a freed window.
fn destroy_window(a: &CApp, w: *mut CWindow) {
    defer::forget(Dead::Window(w)); // (a destroy that waited: it happens now)
    let st = a.st();
    st.windows.retain(|x| *x != w);
    st.events.retain(|e| e.window != w as RfWindow);
    // SAFETY: made by rfCreateWindow, freed only here.
    let mut b = unsafe { Box::from_raw(w) };
    close(st, &mut b);
    b.magic = 0;
}

/// The platform window goes; the handle stays.
fn close(st: &mut AppState, w: &mut CWindow) {
    if let Some(aw) = w.win.take() {
        aw.close_access(&mut st.access);
    }
    // SAFETY: the context outlives its window (see `context_destroyed`).
    if let Some(c) = unsafe { w.ctx.as_ref() } {
        c.window.set(std::ptr::null_mut());
    }
    w.ctx = std::ptr::null();
}

/// rfDestroyContext: the window that shows the context closes.
pub(crate) fn context_destroyed(c: &CContext) {
    let w = c.window.get();
    // SAFETY: a window clears this pointer before it is freed.
    let Some(w) = (unsafe { w.as_mut() }) else { return };
    // SAFETY: the app outlives its windows.
    let a = unsafe { &*w.app };
    close(a.st(), w);
}

/// A destroy that waited (defer.rs). Owner thread; the app is not busy.
pub(crate) unsafe fn destroy_window_now(w: *mut CWindow) {
    // SAFETY: the window is alive (see the caller) and its app outlives it.
    destroy_window(unsafe { &*(*w).app }, w);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDestroyWindow(window: RfWindow) {
    let _ = guard(|| {
        // SAFETY: a handle from rfCreateWindow (the magic catches some misuse).
        let w = unsafe { (window as *mut CWindow).as_mut() };
        let Some(w) = w.filter(|w| w.magic == WINDOW_MAGIC) else { return RF_ERROR_INVALID_HANDLE };
        // SAFETY: the window's app lives longer than the window.
        let a = unsafe { &*w.app };
        if std::thread::current().id() != a.owner {
            return fail(RF_ERROR_WRONG_THREAD, "rfDestroyWindow: only on the thread that made the app");
        }
        if std::mem::replace(&mut w.dying, true) {
            return RF_SUCCESS; // asked for already: it is on its way
        }
        if a.busy.get() {
            // Called from an engine callback while the app hands out
            // events or draws: the window may be the one in use. It is
            // destroyed when that is over.
            defer::later(Dead::Window(w));
            return RF_SUCCESS;
        }
        destroy_window(a, w);
        RF_SUCCESS
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetWindowState(window: RfWindow, pState: *mut RfWindowState) -> RfResult {
    guard(|| {
        let Some(out) = (unsafe { pState.as_mut() }) else { return crate::null_arg("pState") };
        with_window(window, |aw, _| {
            let (width, height, scale) = aw.window.size();
            let pos = aw.window.position();
            *out = RfWindowState {
                sType: RF_STRUCTURE_TYPE_WINDOW_STATE,
                pNext: std::ptr::null(),
                width,
                height,
                scale,
                x: pos.map_or(0, |p| p.0),
                y: pos.map_or(0, |p| p.1),
                hasPosition: pos.is_some() as RfBool32,
                visible: aw.window.is_visible() as RfBool32,
                focused: aw.focused as RfBool32,
                fullscreen: aw.window.is_fullscreen() as RfBool32,
                gpu: aw.renderer.is_gpu() as RfBool32,
                transparent: aw.window.is_transparent() as RfBool32,
                material: aw.window.material() as RfWindowMaterial,
                maximized: aw.window.is_maximized() as RfBool32,
                shown: aw.is_shown() as RfBool32,
            };
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetWindowTitle(window: RfWindow, title: *const c_char, titleLength: usize) -> RfResult {
    guard(|| {
        let Some(title) = text_of(title, titleLength) else { return crate::bad_text("title") };
        with_window(window, |aw, _| {
            aw.window.set_title(&title);
            aw.title = title; // what screen readers say
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetWindowSize(window: RfWindow, width: u32, height: u32) -> RfResult {
    guard(|| {
        with_window(window, |aw, _| {
            aw.window.set_size(width, height);
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetWindowMinSize(window: RfWindow, width: u32, height: u32) -> RfResult {
    guard(|| {
        with_window(window, |aw, _| {
            aw.window.set_min_size((width > 0 || height > 0).then_some((width, height)));
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetWindowPosition(window: RfWindow, x: i32, y: i32) -> RfResult {
    guard(|| {
        with_window(window, |aw, _| {
            aw.window.set_position(x, y);
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetWindowVisible(window: RfWindow, visible: RfBool32) -> RfResult {
    guard(|| {
        with_window(window, |aw, _| {
            aw.window.set_visible(visible != 0);
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFocusWindow(window: RfWindow) -> RfResult {
    guard(|| {
        with_window(window, |aw, _| {
            aw.window.focus();
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetWindowFullscreen(window: RfWindow, fullscreen: RfBool32) -> RfResult {
    guard(|| {
        with_window(window, |aw, _| {
            aw.window.set_fullscreen(fullscreen != 0);
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetWindowMaterial(window: RfWindow, material: RfWindowMaterial) -> RfResult {
    guard(|| {
        let Some(material) = material_of(material) else { return RF_ERROR_INVALID_ARGUMENT };
        with_window(window, |aw, _| {
            aw.window.set_material(material);
            RF_SUCCESS
        })
    })
}

// ---- services ------------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetClipboardText(window: RfWindow, text: *const c_char, textLength: usize) -> RfResult {
    guard(|| {
        let Some(text) = text_of(text, textLength) else { return crate::bad_text("text") };
        with_window(window, |aw, _| {
            aw.window.set_clipboard(&text);
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRequestClipboardText(window: RfWindow) -> RfResult {
    guard(|| {
        with_window(window, |aw, w| {
            w.pastes += 1; // the answer is the app's, not a text field's
            aw.window.request_clipboard();
            RF_SUCCESS
        })
    })
}

/// "Images|*.png;*.jpg" lines as dialog filters.
fn filters(mut d: rf_services::FileDialog, text: &str) -> rf_services::FileDialog {
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (name, patterns) = line.split_once('|').unwrap_or((line, line));
        let patterns: Vec<&str> = patterns.split(';').map(str::trim).filter(|p| !p.is_empty()).collect();
        d = d.filter(name.trim(), &patterns);
    }
    d
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfShowFileDialog(app: RfApp, pInfo: *const RfFileDialogInfo, pRequest: *mut u64) -> RfResult {
    guard(|| {
        let a = match unsafe { app_ref(app) } {
            Ok(a) => a,
            Err(r) => return r,
        };
        let (Some(info), false) = (unsafe { pInfo.as_ref() }, pRequest.is_null()) else { return RF_ERROR_INVALID_ARGUMENT };
        if info.sType != RF_STRUCTURE_TYPE_FILE_DIALOG_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfShowFileDialog: sType must be RF_STRUCTURE_TYPE_FILE_DIALOG_INFO");
        }
        let texts = [(info.title, info.titleLength), (info.filters, info.filtersLength), (info.folder, info.folderLength), (info.name, info.nameLength), (info.acceptLabel, info.acceptLabelLength)];
        let Some([title, filter_text, folder, name, accept]) = texts.map(|(p, n)| text_of(p, n)).into_iter().collect::<Option<Vec<_>>>().and_then(|v| <[String; 5]>::try_from(v).ok()) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfShowFileDialog: the strings must be UTF-8");
        };
        let mut d = filters(rf_services::FileDialog::new(&title), &filter_text).name(&name).accept_label(&accept);
        if !folder.is_empty() {
            d = d.folder(folder);
        }
        // SAFETY: a window handle or NULL.
        if let Some(aw) = unsafe { (info.parent as *const CWindow).as_ref() }.filter(|w| w.magic == WINDOW_MAGIC).and_then(|w| w.win.as_ref()) {
            d = d.parent(rf_app::parent_window(&aw.window));
        }
        let s = &mut a.st().services;
        let id = match info.r#type {
            RF_FILE_DIALOG_OPEN => s.open_files(&d),
            RF_FILE_DIALOG_OPEN_MULTIPLE => s.open_files(&d.multiple()),
            RF_FILE_DIALOG_SAVE => s.save_file(&d),
            RF_FILE_DIALOG_FOLDER => s.choose_folder(&d),
            _ => return fail(RF_ERROR_INVALID_ARGUMENT, "rfShowFileDialog: unknown type"),
        };
        unsafe { *pRequest = id.0 };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfOpenUrl(app: RfApp, url: *const c_char, urlLength: usize, pRequest: *mut u64) -> RfResult {
    guard(|| {
        let a = match unsafe { app_ref(app) } {
            Ok(a) => a,
            Err(r) => return r,
        };
        let (Some(url), false) = (text_of(url, urlLength), pRequest.is_null()) else { return RF_ERROR_INVALID_ARGUMENT };
        match a.st().services.open_url(&url) {
            Ok(id) => {
                unsafe { *pRequest = id.0 };
                RF_SUCCESS
            }
            Err(e) => fail(RF_ERROR_INVALID_ARGUMENT, format!("rfOpenUrl: {e}")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfShare(app: RfApp, pInfo: *const RfShareInfo, pRequest: *mut u64) -> RfResult {
    guard(|| {
        let a = match unsafe { app_ref(app) } {
            Ok(a) => a,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if pRequest.is_null() {
            return crate::null_arg("pRequest");
        }
        if info.sType != RF_STRUCTURE_TYPE_SHARE_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfShare: sType must be RF_STRUCTURE_TYPE_SHARE_INFO");
        }
        let texts = [(info.title, info.titleLength), (info.text, info.textLength), (info.url, info.urlLength), (info.files, info.filesLength)];
        let Some([title, text, url, files]) = texts.map(|(p, n)| text_of(p, n)).into_iter().collect::<Option<Vec<_>>>().and_then(|v| <[String; 4]>::try_from(v).ok()) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfShare: the strings must be UTF-8");
        };
        let mut share = rf_services::Share::new().title(&title).text(&text).url(&url);
        for f in files.lines().map(str::trim).filter(|l| !l.is_empty()) {
            share = share.file(f);
        }
        let id = a.st().services.share(&share);
        unsafe { *pRequest = id.0 };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn rfCanShare() -> RfBool32 {
    guard_or(0, || rf_services::can_share() as RfBool32)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRequestPassword(app: RfApp, window: RfWindow, pRequest: *mut u64) -> RfResult {
    guard(|| {
        let a = match unsafe { app_ref(app) } {
            Ok(a) => a,
            Err(r) => return r,
        };
        if pRequest.is_null() {
            return crate::null_arg("pRequest");
        }
        // SAFETY: a window handle or NULL.
        let parent = match unsafe { (window as *const CWindow).as_ref() }.filter(|w| w.magic == WINDOW_MAGIC).and_then(|w| w.win.as_ref()) {
            Some(aw) => rf_app::parent_window(&aw.window),
            None => rf_services::ParentWindow::None,
        };
        let id = a.st().services.pick_password(parent);
        unsafe { *pRequest = id.0 };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfBiometric(app: RfApp, pInfo: *const RfBiometricInfo, pRequest: *mut u64) -> RfResult {
    guard(|| {
        let a = match unsafe { app_ref(app) } {
            Ok(a) => a,
            Err(r) => return r,
        };
        if pRequest.is_null() {
            return crate::null_arg("pRequest");
        }
        let (info, store) = match crate::credentials::biometric_info(pInfo) {
            Ok(i) => i,
            Err(r) => return r,
        };
        let services = &mut a.st().services;
        services.set_biometric_store(store);
        let id = services.biometric(&info);
        unsafe { *pRequest = id.0 };
        RF_SUCCESS
    })
}

/// The RF_APP_EVENT_BIOMETRIC of an answer.
fn biometric_event(request: u64, answer: rf_services::BiometricAnswer) -> AppEvent {
    use rf_services::{BiometricAnswer as A, Biometry as B};
    let mut e = AppEvent { request, ..AppEvent::new(RF_APP_EVENT_BIOMETRIC, std::ptr::null_mut()) };
    e.biometric.0 = match answer {
        A::Status(s) => {
            let biometry = match s.biometry {
                B::None => RF_BIOMETRY_NONE,
                B::FaceId => RF_BIOMETRY_FACE_ID,
                B::TouchId => RF_BIOMETRY_TOUCH_ID,
                B::OpticId => RF_BIOMETRY_OPTIC_ID,
                B::Fingerprint => RF_BIOMETRY_FINGERPRINT,
                B::Face => RF_BIOMETRY_FACE,
                B::Iris => RF_BIOMETRY_IRIS,
                B::Strong => RF_BIOMETRY_STRONG,
            };
            (e.biometric.1, e.biometric.2) = (biometry, s.saved);
            RF_BIOMETRIC_RESULT_STATUS
        }
        A::Saved => RF_BIOMETRIC_RESULT_SAVED,
        A::Secret(secret) => {
            e.secret = secret;
            RF_BIOMETRIC_RESULT_SECRET
        }
        A::Deleted => RF_BIOMETRIC_RESULT_DELETED,
        A::Cancelled => RF_BIOMETRIC_RESULT_CANCELLED,
        A::Missing => RF_BIOMETRIC_RESULT_MISSING,
    };
    e
}

#[unsafe(no_mangle)]
pub extern "C" fn rfCanRequestPassword() -> RfBool32 {
    guard_or(0, || rf_services::can_pick_password() as RfBool32)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfNextAppEvent(app: RfApp, pEvent: *mut RfAppEvent) -> RfResult {
    guard(|| {
        let a = match unsafe { app_ref(app) } {
            Ok(a) => a,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pEvent.as_mut() }) else { return crate::null_arg("pEvent") };
        let st = a.st();
        let Some(e) = st.events.pop_front() else { return RF_EMPTY };
        *out = RfAppEvent {
            sType: RF_STRUCTURE_TYPE_APP_EVENT,
            pNext: std::ptr::null(),
            r#type: e.ty,
            window: e.window,
            width: e.size.0,
            height: e.size.1,
            scale: e.scale,
            x: e.pos.0,
            y: e.pos.1,
            focused: e.focused as RfBool32,
            dark: e.appearance.dark as RfBool32,
            reducedMotion: e.appearance.reduced_motion as RfBool32,
            highContrast: e.appearance.high_contrast as RfBool32,
            reducedTransparency: e.appearance.reduced_transparency as RfBool32,
            accentColor: e.appearance.accent.unwrap_or(0),
            request: e.request,
            text: if e.text.is_empty() { std::ptr::null() } else { e.text.as_ptr() as *const c_char },
            textLength: e.text.len(),
            lifecycle: e.lifecycle,
            secret: if e.secret.is_empty() { std::ptr::null() } else { e.secret.bytes().as_ptr() as *const c_char },
            secretLength: e.secret.bytes().len(),
            biometric: e.biometric.0,
            biometry: e.biometric.1,
            saved: e.biometric.2 as RfBool32,
        };
        st.last_event = Some(e); // keeps the text alive (and zeroes the secret of the one before)
        RF_SUCCESS
    })
}

// ---- the loop --------------------------------------------------------------------

/// How long the loop may sleep: `limit` (None: forever), but not past what
/// a window (with the add-ins of its context) or `RF_AUTOCLOSE_MS` needs.
fn wait_time(st: &AppState, limit: Option<Duration>) -> Option<Duration> {
    let windows = st.windows.iter().filter_map(|w| unsafe { (**w).win.as_ref() }?.timeout());
    let close = st.close_at.map(|t| t.saturating_duration_since(Instant::now()));
    // the autosave of the saved state, while a change waits
    let save = st.saved.as_ref().and_then(|s| s.timeout());
    limit.into_iter().chain(windows).chain(close).chain(save).min()
}

/// The app should stop: rfQuit, a quitOnClose close, or RF_AUTOCLOSE_MS.
fn should_quit(a: &CApp) -> bool {
    a.quit.load(Ordering::Relaxed) || a.st().close_at.is_some_and(|t| Instant::now() >= t)
}

/// One wait for events, and the events handed to the windows.
fn pump(a: &CApp, limit: Option<Duration>) {
    let st = a.st();
    let timeout = wait_time(st, limit);
    let events = st.platform.wait_events(timeout);
    let _busy = AppBusy::enter(a);
    for e in events {
        dispatch(st, a, e);
    }
    if let Some(saved) = &mut st.saved {
        saved.tick();
    }
    for e in st.services.take_events() {
        let event = match e {
            rf_services::Event::Files { request, paths } => {
                let text = paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n");
                AppEvent { request: request.0, ..AppEvent::new(RF_APP_EVENT_FILES_CHOSEN, std::ptr::null_mut()) }.text(text)
            }
            rf_services::Event::Failed { request, error } => AppEvent { request: request.0, ..AppEvent::new(RF_APP_EVENT_REQUEST_FAILED, std::ptr::null_mut()) }.text(error),
            rf_services::Event::Shared { request } => AppEvent { request: request.0, ..AppEvent::new(RF_APP_EVENT_SHARED, std::ptr::null_mut()) },
            rf_services::Event::Password { request, account, password } => AppEvent { request: request.0, secret: password, ..AppEvent::new(RF_APP_EVENT_PASSWORD_CHOSEN, std::ptr::null_mut()) }.text(account),
            rf_services::Event::Launch(l) if !l.urls.is_empty() => AppEvent::new(RF_APP_EVENT_OPEN_URLS, std::ptr::null_mut()).text(l.urls.join("\n")),
            rf_services::Event::Reopen => AppEvent::new(RF_APP_EVENT_REOPEN, std::ptr::null_mut()),
            rf_services::Event::Biometric { request, answer } => biometric_event(request.0, answer),
            _ => continue,
        };
        st.events.push_back(event);
    }
    let look = st.platform.appearance();
    if look != st.appearance {
        st.appearance = look;
        st.events.push_back(AppEvent { appearance: look, ..AppEvent::new(RF_APP_EVENT_APPEARANCE_CHANGED, std::ptr::null_mut()) });
        for w in &st.windows {
            if let Some(aw) = unsafe { (**w).win.as_mut() } {
                rf_app::apply_appearance(aw.ui.ui_mut(), &look);
            }
        }
    }
    // what screen readers asked of each window, as if the user did it
    for &w in &st.windows {
        let w = unsafe { &mut *w };
        let (Some(aw), Some(c)) = (w.win.as_mut(), unsafe { w.ctx.as_ref() }) else { continue };
        // (copy, cut and paste for a screen reader are done in there)
        let asked = aw.access_actions(&mut st.access);
        if asked.is_empty() {
            continue;
        }
        let _in_use = Busy::enter(&c.busy); // the window works with the context's Ui
        let ui = aw.ui.ui_mut();
        let asked = match unsafe { &mut *c.widgets.get() } {
            Some(widgets) => widgets.handle_all(ui, asked),
            None => asked,
        };
        unsafe { (*c.actions.get()).0.extend(asked) };
    }
}

/// One window event: to the add-ins' own windows, the window, the app's events.
fn dispatch(st: &mut AppState, a: &CApp, e: pf::Event) {
    let id = e.window();
    // a window of a developer tool (`rfInstallTools`): never the app's
    if rf_app::claim_add_in_event(&e) {
        return;
    }
    // the saved state follows the kept windows (sizes; a close or quit writes it)
    if let Some(saved) = &mut st.saved {
        for &w in &st.windows {
            let w = unsafe { &*w };
            if let (Some(key), Some(aw)) = (&w.state_key, &w.win) {
                saved.observe(key, &aw.window, &st.platform, &e);
            }
        }
    }
    if let pf::Event::Lifecycle { change, .. } = e {
        return lifecycle(st, id, change, &e);
    }
    let Some(&wp) = st.windows.iter().find(|w| unsafe { (***w).id } == id) else { return };
    let w = unsafe { &mut *wp };
    let (Some(aw), Some(c)) = (w.win.as_mut(), unsafe { w.ctx.as_ref() }) else { return };
    let handle = wp as RfWindow;
    let event = |ty| AppEvent::new(ty, handle);
    // The window works with the context's Ui: C code that runs meanwhile
    // (engine callbacks) gets RF_ERROR_BUSY from the context's owner
    // functions, and a destroy of the context waits.
    let _in_use = Busy::enter(&c.busy);
    let actions = match &e {
        pf::Event::CloseRequested { .. } => {
            st.events.push_back(event(RF_APP_EVENT_CLOSE_REQUESTED));
            if w.quit_on_close {
                a.quit.store(true, Ordering::Relaxed);
            }
            Vec::new()
        }
        pf::Event::Resized { width, height, scale, .. } => {
            st.events.push_back(AppEvent { size: (*width, *height), scale: *scale, ..event(RF_APP_EVENT_RESIZED) });
            if *scale != w.scale {
                w.scale = *scale;
                st.events.push_back(AppEvent { scale: *scale, ..event(RF_APP_EVENT_SCALE_CHANGED) });
            }
            aw.event(&e)
        }
        pf::Event::Focused { focused, .. } => {
            st.events.push_back(AppEvent { focused: *focused, ..event(RF_APP_EVENT_FOCUS_CHANGED) });
            aw.event(&e)
        }
        pf::Event::Clipboard { text, .. } if w.pastes > 0 => {
            w.pastes -= 1;
            st.events.push_back(event(RF_APP_EVENT_CLIPBOARD_TEXT).text(text.clone().unwrap_or_default()));
            Vec::new()
        }
        pf::Event::DragEnter { .. } | pf::Event::DragMove { .. } if w.accept_files => {
            if let pf::Event::DragEnter { mimes, .. } = &e {
                w.files_offered = mimes.iter().any(|m| pf::same_mime(m, pf::mime::URI_LIST));
            }
            let actions = aw.event(&e);
            // no node takes it: the window takes the files
            w.file_drag = w.files_offered && aw.ui.ui().drop_accept().is_none();
            if w.file_drag {
                aw.window.accept_drop(Some(pf::mime::URI_LIST), pf::DragAction::Copy);
            }
            actions
        }
        pf::Event::Drop { x, y, data, .. } if w.file_drag => {
            w.file_drag = false;
            let paths: Vec<String> = data.iter().flat_map(|d| d.paths()).map(|p| p.to_string_lossy().into_owned()).collect();
            st.events.push_back(AppEvent { pos: (*x, *y), ..event(RF_APP_EVENT_FILE_DROP) }.text(paths.join("\n")));
            aw.event(&pf::Event::DragLeave { window: id }) // the UI's drag ends
        }
        pf::Event::DragLeave { .. } => {
            w.file_drag = false;
            aw.event(&e)
        }
        _ => aw.event(&e),
    };
    unsafe { (*c.actions.get()).0.extend(actions) };
}

/// A lifecycle change: the app's event, and each window it is for hears
/// of it (its env signals; a hidden window stops drawing).
fn lifecycle(st: &mut AppState, id: pf::WindowId, change: pf::Lifecycle, e: &pf::Event) {
    let value = match change {
        pf::Lifecycle::Shown => RF_LIFECYCLE_SHOWN,
        pf::Lifecycle::Hidden => RF_LIFECYCLE_HIDDEN,
        pf::Lifecycle::Freeze => RF_LIFECYCLE_FREEZE,
        pf::Lifecycle::Resume => RF_LIFECYCLE_RESUME,
        pf::Lifecycle::LowMemory => RF_LIFECYCLE_LOW_MEMORY,
        pf::Lifecycle::QuitRequested => RF_LIFECYCLE_QUIT_REQUESTED,
        pf::Lifecycle::Online => RF_LIFECYCLE_ONLINE,
        pf::Lifecycle::Offline => RF_LIFECYCLE_OFFLINE,
    };
    let app_wide = id == pf::WindowId::APP;
    let mut handle: RfWindow = std::ptr::null_mut();
    for &wp in &st.windows {
        let w = unsafe { &mut *wp };
        if !app_wide && w.id != id {
            continue;
        }
        if !app_wide {
            handle = wp as RfWindow;
        }
        if let (Some(aw), Some(c)) = (w.win.as_mut(), unsafe { w.ctx.as_ref() }) {
            let _in_use = Busy::enter(&c.busy);
            aw.event(e);
        }
    }
    if !app_wide && handle.is_null() {
        return; // a window that is gone
    }
    st.events.push_back(AppEvent { lifecycle: value, ..AppEvent::new(RF_APP_EVENT_LIFECYCLE, handle) });
}

/// Draw a window when its picture changed. True when it drew.
fn render(a: &CApp, wp: *mut CWindow) -> bool {
    let st = a.st();
    let w = unsafe { &mut *wp };
    let (Some(aw), Some(c)) = (w.win.as_mut(), unsafe { w.ctx.as_ref() }) else { return false };
    if c.is_busy() {
        return false; // (cannot happen on the owner thread outside callbacks)
    }
    // Both marks are guards: a panic in the draw (caught at the boundary)
    // takes them off, so the app and the context stay usable. The context
    // is marked too, because the window works with its Ui: a target
    // renderer of the app that runs in the draw must not change or destroy
    // the context under it.
    let _busy = AppBusy::enter(a);
    let _in_use = Busy::enter(&c.busy);
    before_update(c, aw.ui.ui_mut());
    let drew = aw.draw();
    aw.update_access(&mut st.access, drew);
    drew
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRun(app: RfApp, frame: RfFrameFn, userData: *mut std::ffi::c_void) -> RfResult {
    guard(|| {
        let a = match unsafe { app_ref(app) } {
            Ok(a) => a,
            Err(r) => return r,
        };
        if a.in_run.get() {
            return fail(RF_ERROR_BUSY, "rfRun: called from inside the frame callback");
        }
        // While rfRun is on the stack the app is in use: rfDestroyApp from
        // the frame callback waits until rfRun returns (defer.rs).
        a.in_run.set(true);
        let _in_run = Reset(&a.in_run);
        // draw first: windows show their UI before the first event
        for w in a.st().windows.clone() {
            render(a, w);
        }
        // `defer::here()`: between the steps nothing is in use, so contexts
        // and windows whose destroy call had to wait are destroyed now.
        defer::here();
        while !should_quit(a) && !a.st().windows.is_empty() {
            pump(a, None);
            defer::here();
            if let Some(f) = frame {
                a.st().in_frame = true;
                // no borrow of the app is held here: the callback may call anything
                let go_on = unsafe { f(userData, app) };
                a.st().in_frame = false;
                if go_on == 0 || a.dying.get() {
                    break;
                }
            }
            for w in a.st().windows.clone() {
                render(a, w);
                defer::here();
            }
        }
        a.quit.store(false, Ordering::Relaxed); // a later rfRun runs again
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPollEvents(app: RfApp, timeoutNs: u64) -> RfResult {
    guard(|| {
        let a = match unsafe { app_ref(app) } {
            Ok(a) => a,
            Err(r) => return r,
        };
        if a.st().in_frame {
            return fail(RF_ERROR_BUSY, "rfPollEvents: called from inside the frame callback of rfRun");
        }
        if should_quit(a) {
            return RF_EMPTY;
        }
        pump(a, (timeoutNs != u64::MAX).then(|| Duration::from_nanos(timeoutNs)));
        if should_quit(a) { RF_EMPTY } else { RF_SUCCESS }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRenderWindow(window: RfWindow) -> RfResult {
    guard(|| match unsafe { open_window(window) } {
        Ok((a, w)) => {
            if render(a, w) {
                RF_SUCCESS
            } else {
                RF_EMPTY
            }
        }
        Err(r) => r,
    })
}

/// The app of a handle, from any thread (only `waker` and `quit` are used).
unsafe fn any_thread<'a>(app: RfApp) -> Option<&'a CApp> {
    unsafe { (app as *const CApp).as_ref() }.filter(|a| a.magic == APP_MAGIC)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWakeApp(app: RfApp) -> RfResult {
    guard(|| match unsafe { any_thread(app) } {
        Some(a) => {
            a.waker.wake();
            RF_SUCCESS
        }
        None => RF_ERROR_INVALID_HANDLE,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfQuit(app: RfApp) -> RfResult {
    guard(|| match unsafe { any_thread(app) } {
        Some(a) => {
            a.quit.store(true, Ordering::Relaxed);
            a.waker.wake();
            RF_SUCCESS
        }
        None => RF_ERROR_INVALID_HANDLE,
    })
}

// ---- for tests (Rust only, not in the C API) -------------------------------

/// Tests: give the headless backend of `app` an event, as if the system
/// sent it (`Platform::inject`). The window of `window` names the event's
/// window: pass the event with any id, it is replaced.
#[doc(hidden)]
pub unsafe fn test_inject(app: RfApp, window: RfWindow, event: pf::Event) {
    let (Some(a), Some(w)) = (unsafe { any_thread(app) }, unsafe { (window as *const CWindow).as_ref() }) else { return };
    let mut event = event;
    set_window(&mut event, w.id);
    a.st().platform.inject(event);
}

/// Tests: the headless frame a window showed last (pixels, width, height).
#[doc(hidden)]
pub unsafe fn test_last_frame(window: RfWindow) -> Option<(Vec<u32>, u32, u32)> {
    unsafe { (window as *const CWindow).as_ref() }?.win.as_ref()?.window.last_frame()
}

fn set_window(e: &mut pf::Event, id: pf::WindowId) {
    use pf::Event::*;
    match e {
        Resized { window, .. } | CloseRequested { window } | RedrawRequested { window } | Focused { window, .. } | PointerMoved { window, .. } | PointerLeft { window }
        | PointerButton { window, .. } | Pointer { window, .. } | Wheel { window, .. } | Key { window, .. } | Text { window, .. } | ImePreedit { window, .. } | ImeFinish { window } | Autofill { window, .. } | Clipboard { window, .. }
        | ClipboardData { window, .. } | DragEnter { window, .. } | DragMove { window, .. } | DragLeave { window } | Drop { window, .. } | DragEnded { window, .. }
        | ScrollPhase { window, .. } | Pinch { window, .. } | Frame { window, .. } | Presented { window, .. } | PointerDelta { window, .. } | PointerLockChanged { window, .. } => *window = id,
        // an app-wide change names no window
        Lifecycle { window, change } => *window = if change.is_window() { id } else { pf::WindowId::APP },
    }
}

/// Tests: the headless platform of `app` has these screens (`Platform::inject_monitors`).
#[doc(hidden)]
pub unsafe fn test_inject_monitors(app: RfApp, monitors: Vec<pf::Monitor>) {
    if let Some(a) = unsafe { any_thread(app) } {
        a.st().platform.inject_monitors(monitors);
    }
}

/// Tests: the system asks the headless app to quit; true when it would.
#[doc(hidden)]
pub unsafe fn test_system_quit(app: RfApp) -> bool {
    unsafe { any_thread(app) }.is_none_or(|a| a.st().platform.inject_system_quit())
}

// ---- lifecycle and saved state ------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetWindowMaximized(window: RfWindow, maximized: RfBool32) -> RfResult {
    guard(|| {
        with_window(window, |aw, _| {
            aw.window.set_maximized(maximized != 0);
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetWindowZoom(window: RfWindow, zoom: f32) -> RfResult {
    guard(|| {
        if !zoom.is_finite() || zoom <= 0.0 {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfSetWindowZoom: the zoom is {zoom}; it must be more than 0"));
        }
        with_window(window, |aw, _| {
            aw.set_zoom(zoom);
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetWindowZoom(window: RfWindow, pZoom: *mut f32) -> RfResult {
    guard(|| {
        let Some(out) = (unsafe { pZoom.as_mut() }) else { return crate::null_arg("pZoom") };
        with_window(window, |aw, _| {
            *out = aw.zoom();
            RF_SUCCESS
        })
    })
}

/// The platform's haptic of an `RfHaptic`, or `None` for another value.
fn haptic_of(haptic: RfHaptic) -> Option<pf::Haptic> {
    use pf::Haptic as H;
    Some(match haptic {
        RF_HAPTIC_SELECTION => H::Selection,
        RF_HAPTIC_LIGHT => H::Light,
        RF_HAPTIC_MEDIUM => H::Medium,
        RF_HAPTIC_HEAVY => H::Heavy,
        RF_HAPTIC_SOFT => H::Soft,
        RF_HAPTIC_RIGID => H::Rigid,
        RF_HAPTIC_SUCCESS => H::Success,
        RF_HAPTIC_WARNING => H::Warning,
        RF_HAPTIC_ERROR => H::Error,
        _ => return None,
    })
}

/// `rfPlayHaptic` (`prepare` false: after `delay_ns`) and
/// `rfPrepareHaptic` (true).
fn do_haptic(app: RfApp, haptic: RfHaptic, delay_ns: u64, prepare: bool) -> RfResult {
    let name = if prepare { "rfPrepareHaptic" } else { "rfPlayHaptic" };
    let a = match unsafe { app_ref(app) } {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Some(h) = haptic_of(haptic) else { return fail(RF_ERROR_INVALID_ARGUMENT, format!("{name}: {haptic} is not an RfHaptic")) };
    let st = a.st();
    let done = if prepare {
        st.platform.prepare_haptic(h)
    } else {
        let at = (delay_ns > 0).then(|| rf_util::time::Instant::now() + std::time::Duration::from_nanos(delay_ns));
        st.platform.haptic(pf::HapticInfo { haptic: h, at })
    };
    if done { RF_SUCCESS } else { RF_EMPTY }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPlayHaptic(app: RfApp, pInfo: *const RfHapticInfo) -> RfResult {
    guard(|| {
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_HAPTIC_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfPlayHaptic: RfHapticInfo.sType must be RF_STRUCTURE_TYPE_HAPTIC_INFO");
        }
        do_haptic(app, info.haptic, info.delayNs, false)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPrepareHaptic(app: RfApp, haptic: RfHaptic) -> RfResult {
    guard(|| do_haptic(app, haptic, 0, true))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetPreventQuit(app: RfApp, prevent: RfBool32) -> RfResult {
    guard(|| match unsafe { app_ref(app) } {
        Ok(a) => {
            a.st().platform.set_prevent_quit(prevent != 0);
            RF_SUCCESS
        }
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfOpenSavedState(app: RfApp, pInfo: *const RfSavedStateInfo) -> RfResult {
    guard(|| {
        let a = match unsafe { app_ref(app) } {
            Ok(a) => a,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_SAVED_STATE_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfOpenSavedState: sType must be RF_STRUCTURE_TYPE_SAVED_STATE_INFO");
        }
        let (Some(folder), Some(path)) = (text_of(info.folder, info.folderLength), text_of(info.path, info.pathLength)) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfOpenSavedState: folder and path must be UTF-8");
        };
        let st = a.st();
        let folder = if folder.is_empty() { st.app_id.clone() } else { folder };
        #[cfg(not(target_arch = "wasm32"))]
        let mut saved = if path.is_empty() { rf_app::SavedState::open(&folder) } else { rf_app::SavedState::at(path) };
        #[cfg(target_arch = "wasm32")]
        let mut saved = {
            let _ = path;
            rf_app::SavedState::open(&folder)
        };
        saved.set_autosave((info.autosaveMs > 0).then(|| Duration::from_millis(info.autosaveMs as u64)));
        st.saved = Some(saved);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetSavedValue(app: RfApp, key: *const c_char, keyLength: usize, pValue: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        let a = match unsafe { app_ref(app) } {
            Ok(a) => a,
            Err(r) => return r,
        };
        if pValue.is_null() || pLength.is_null() {
            return crate::null_arg("pValue or pLength");
        }
        let Some(key) = text_of(key, keyLength) else { return crate::bad_text("key") };
        let st = a.st();
        let Some(value) = st.saved.as_ref().and_then(|s| s.get(&key)) else {
            unsafe {
                *pValue = std::ptr::null();
                *pLength = 0;
            }
            return RF_EMPTY;
        };
        st.saved_value = value.to_string();
        unsafe {
            *pValue = st.saved_value.as_ptr() as *const c_char;
            *pLength = st.saved_value.len();
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetSavedValue(app: RfApp, key: *const c_char, keyLength: usize, value: *const c_char, valueLength: usize) -> RfResult {
    guard(|| {
        let a = match unsafe { app_ref(app) } {
            Ok(a) => a,
            Err(r) => return r,
        };
        let (Some(key), Some(value)) = (text_of(key, keyLength), text_of(value, valueLength)) else { return crate::bad_text("key or value") };
        match &mut a.st().saved {
            Some(saved) => {
                saved.set(&key, &value);
                RF_SUCCESS
            }
            None => fail(RF_ERROR_INVALID_ARGUMENT, "rfSetSavedValue: no saved state is open (call rfOpenSavedState first)"),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSaveState(app: RfApp) -> RfResult {
    guard(|| {
        let a = match unsafe { app_ref(app) } {
            Ok(a) => a,
            Err(r) => return r,
        };
        let st = a.st();
        let Some(saved) = &mut st.saved else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfSaveState: no saved state is open (call rfOpenSavedState first)") };
        let monitors = st.platform.monitors();
        for &w in &st.windows {
            let w = unsafe { &*w };
            if let (Some(key), Some(aw)) = (&w.state_key, &w.win) {
                saved.remember_window(key, &aw.window, &monitors);
            }
        }
        match saved.save() {
            Ok(()) => RF_SUCCESS,
            Err(e) => fail(RF_ERROR_IO, format!("rfSaveState: {e}")),
        }
    })
}

/// Tests: the user drops `data` on the window at (x, y) (`Platform::inject_drop`).
#[doc(hidden)]
pub unsafe fn test_inject_drop(app: RfApp, window: RfWindow, x: f32, y: f32, data: &pf::MimeData) {
    let (Some(a), Some(w)) = (unsafe { any_thread(app) }, unsafe { (window as *const CWindow).as_ref() }) else { return };
    a.st().platform.inject_drop(w.id, x, y, data);
}
